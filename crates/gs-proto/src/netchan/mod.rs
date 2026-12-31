//! The netchan layer of the original engine: sequence and ack words, reliable messages, fragment
//! streams for normal messages and file transfers, the rate choke, and the Munge2 wrapping of every
//! packet.
//!
//! This module builds and reads packets. Its owner has the socket and the other end of
//! [`Env`] and [`Line`]: the settings go in, and console lines, commands and drops come out.
//!
//! # Where the original engine is unsafe
//!
//! - `Netchan_CreateFragments_` and `Netchan_CopyNormalFragments` test four bytes for
//!   `"BZ2\0"` even when the message is shorter, so they read stale bytes. A message under
//!   four bytes never matches here.
//! - A file header longer than a fragment gives the first piece a negative size, which is then
//!   read outside of the buffer. Such a file is refused here.
//! - The list of received fragments grows with every new fragment id. Here it stops one past the
//!   longest list that can complete; a longer one never completes in the original engine either.

mod frag;

use crate::text::Text as _;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;

use bzip2::{Action, Compress, Compression, Decompress, Status};

use crate::munge::{com_munge2, com_unmunge2};
use frag::{find_or_insert, Batch, Body, FragBuf, Waiting};

/// MAX_UDP_PACKET: the send buffer of Netchan_Transmit.
pub const MAX_UDP_PACKET: usize = 4010;
/// MAX_MSGLEN: the longest message that goes out whole.
pub const MAX_MSGLEN: usize = 3990;
/// NET_MAX_PAYLOAD: the room for the reliable message that waits for its packet, and for a received
/// message.
pub const NET_MAX_PAYLOAD: usize = 65536;
/// MAX_ROUTEABLE_PACKET.
pub const MAX_ROUTEABLE_PACKET: usize = 1400;
/// MAX_RELIABLE_PAYLOAD.
pub const MAX_RELIABLE_PAYLOAD: usize = 1200;
/// UDP_HEADER_SIZE: what the rate counts for each packet besides its bytes.
const UDP_HEADER_SIZE: usize = 28;
/// `MAX_LATENT`, the number of sent/received packet samples in one flow window.
const MAX_LATENT: usize = 32;
/// `FLOW_OUTGOING` and `FLOW_INCOMING`.
const FLOW_OUTGOING: usize = 0;
const FLOW_INCOMING: usize = 1;
/// FRAGMENT_MAX_SIZE: the longest fragment a peer may send.
pub const FRAGMENT_MAX_SIZE: usize = 1024;
/// MAX_NORMAL_FRAGMENTS and MAX_FILE_FRAGMENTS: the most fragments a peer may send for one message,
/// by stream.
const MAX_FRAGMENTS: [usize; MAX_STREAMS] = [512, 1280];
/// MAX_STREAMS.
pub const MAX_STREAMS: usize = 2;
/// FRAG_NORMAL_STREAM.
pub const FRAG_NORMAL_STREAM: usize = 0;
/// FRAG_FILE_STREAM.
pub const FRAG_FILE_STREAM: usize = 1;
/// MAX_PATH from the engine headers.
pub const MAX_PATH: usize = 260;
/// NET_DECOMPRESS_MAX_TIMES.
const NET_DECOMPRESS_MAX_TIMES: usize = 10;
/// DEFAULT_RATE.
const DEFAULT_RATE: f64 = 30000.0;
/// svc_nop, used to pad packets shorter than 16 bytes.
const SVC_NOP: u8 = 1;
/// Magic that marks a BZ2 payload (`"BZ2\0"`).
const BZ2_MAGIC: [u8; 4] = *b"BZ2\0";

/// MAKE_FRAGID.
pub fn make_fragid(id: u32, count: u32) -> u32 {
    ((id & 0xffff) << 16) | (count & 0xffff)
}

/// FRAG_GETID.
pub fn frag_getid(fragid: u32) -> u32 {
    (fragid >> 16) & 0xffff
}

/// FRAG_GETCOUNT.
pub fn frag_getcount(fragid: u32) -> u32 {
    fragid & 0xffff
}

/// The clocks and cvars a channel reads. The owner refreshes them before it uses the channel.
/// The default is a client's end: it takes any compressed message and writes received files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Env {
    pub realtime: f64,
    /// `g_psv.time`, for the lines of `net_showpackets`.
    pub time: f64,
    /// `sv_lan_rate` while it replaces the rate of each client.
    pub lan_rate: Option<f64>,
    /// `g_pcls.state == ca_dedicated`: refuses received files that are not customizations.
    pub dedicated: bool,
    pub net_showpackets: f32,
    pub net_showdrop: f32,
    pub sv_filetransfercompression: f32,
    pub sv_filetransfermaxsize: f32,
    pub decompression: f32,
    pub decompression_max_ratio: f32,
    pub decompression_max_size: f32,
    pub decompression_min_failures: f32,
    pub decompression_max_failures: f32,
    pub decompression_min_failuretime: f32,
    pub decompression_punish: f32,
}

impl Default for Env {
    fn default() -> Self {
        Self {
            realtime: 1.0,
            time: 0.0,
            lan_rate: None,
            dedicated: false,
            net_showpackets: 0.0,
            net_showdrop: 0.0,
            sv_filetransfercompression: 0.0,
            sv_filetransfermaxsize: 10_485_760.0,
            decompression: 1.0,
            decompression_max_ratio: 0.0,
            decompression_max_size: 65536.0,
            decompression_min_failures: 4.0,
            decompression_max_failures: 10.0,
            decompression_min_failuretime: 0.1,
            decompression_punish: -1.0,
        }
    }
}

/// What a channel asks of its owner, in order. Lines have no newline at the end.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// Con_Printf.
    Con(String),
    /// Con_DPrintf.
    Dev(String),
    /// Cbuf_AddText.
    Command(String),
    /// Cvar_SetValue.
    SetCvar(&'static str, f32),
    /// SV_DropClient with this reason.
    Drop(&'static str),
}

/// A file that can be sent in fragments. It can be a disk path or a bounded range in an archive.
pub trait FileSource: Send + Sync {
    fn size(&self) -> Option<usize>;
    fn time(&self) -> Option<u64>;
    fn read_all(&self) -> io::Result<Vec<u8>>;
    /// Appends exactly `size` bytes. A failed short read leaves the engine's zero-filled bytes.
    fn read_piece(&self, offset: usize, size: usize, out: &mut Vec<u8>);
}

impl FileSource for PathBuf {
    fn size(&self) -> Option<usize> {
        let metadata = fs::metadata(self).ok()?;
        metadata
            .is_file()
            .then(|| usize::try_from(metadata.len()).ok())
            .flatten()
    }

    fn time(&self) -> Option<u64> {
        let time = fs::metadata(self).ok()?.modified().ok()?;
        time.duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|time| time.as_secs())
    }

    fn read_all(&self) -> io::Result<Vec<u8>> {
        fs::read(self)
    }

    fn read_piece(&self, offset: usize, size: usize, out: &mut Vec<u8>) {
        read_path_piece(self, offset, size, out);
    }
}

/// The files a channel sends and receives.
pub trait Files: Send {
    /// A file that exists.
    fn find(&self, name: &str) -> Option<Arc<dyn FileSource>>;
    /// Where a new file goes.
    fn target(&self, name: &str) -> PathBuf;
}

/// One folder.
impl Files for PathBuf {
    fn find(&self, name: &str) -> Option<Arc<dyn FileSource>> {
        let path = self.join(crate::text::path(name));
        path.is_file()
            .then(|| Arc::new(path) as Arc<dyn FileSource>)
    }

    fn target(&self, name: &str) -> PathBuf {
        self.join(crate::text::path(name))
    }
}

/// The engine's `net_message`: the bytes and the read position (`msg_readcount`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetMessage {
    pub data: Vec<u8>,
    pub readcount: usize,
    /// `msg_badread`: a read went past the end.
    pub badread: bool,
}

/// A C string read from a network message, plus the `msg_badread` state after that read.
/// The byte slice borrows the packet and so does not allocate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadString<'a> {
    pub bytes: &'a [u8],
    pub badread: bool,
}

impl NetMessage {
    pub fn new(data: Vec<u8>) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    /// SZ_Clear.
    pub fn clear(&mut self) {
        self.data.clear();
        self.readcount = 0;
    }

    /// The original engine returns -1 after the message end. `None` is that sentinel; both forms
    /// set `msg_badread` and leave the cursor at the first unread byte.
    pub fn read_byte(&mut self) -> Option<u8> {
        self.read_bytes().map(|[b]| b)
    }

    fn read_bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.read_buf(N).and_then(|s| s.try_into().ok())
    }

    pub fn read_buf(&mut self, len: usize) -> Option<&[u8]> {
        let end = self.readcount.checked_add(len);
        let Some(s) = end.and_then(|end| self.data.get(self.readcount..end)) else {
            self.badread = true;
            return None;
        };
        self.readcount += len;
        Some(s)
    }

    pub fn read_short(&mut self) -> Option<i16> {
        Some(i16::from_le_bytes(self.read_bytes()?))
    }

    pub fn read_long(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.read_bytes()?))
    }

    /// Reads up to the NUL or the end, at most 8191 bytes. A byte of 0xff, a letter in some code
    /// pages, stays in the string: MSG_ReadChar reads unsigned bytes. The returned slice is in
    /// `net_message`, like the engine's static reader buffer, and needs no per-packet allocation.
    pub fn read_string(&mut self) -> &[u8] {
        let range = self.read_string_range();
        &self.data[range]
    }

    /// `MSG_ReadString` together with the bad-read result it left. This lets a caller retain the
    /// borrowed text while making the same refusal decision as the original caller.
    pub fn read_string_with_status(&mut self) -> ReadString<'_> {
        let range = self.read_string_range();
        let badread = self.badread;
        ReadString {
            bytes: &self.data[range],
            badread,
        }
    }

    fn read_string_range(&mut self) -> std::ops::Range<usize> {
        let start = self.readcount;
        let mut length = 0;
        while let Some(c) = self.read_byte() {
            if c == 0 || length >= 8191 {
                break;
            }
            length += 1;
        }
        start..start + length
    }
}

/// Q_strncpy into a buffer of `cap` bytes: at most `cap - 1` bytes kept.
fn truncate_name(bytes: &[u8], cap: usize) -> String {
    let n = bytes.len().min(cap - 1);
    crate::text::decode(&bytes[..n]).into_owned()
}

/// `FragStats_t`: when a stream brought messages that unpack to far more than their size.
#[derive(Default)]
struct FragStats {
    times: [f32; NET_DECOMPRESS_MAX_TIMES],
    count: usize,
}

/// One `flowstats_t` sample: the datagram size with UDP header and its realtime.
#[derive(Clone, Copy, Default)]
struct FlowStat {
    size: i32,
    time: f64,
}

/// One direction of `netchan_t::flow`.
#[derive(Clone)]
struct Flow {
    stats: [FlowStat; MAX_LATENT],
    current: i32,
    next_compute: f64,
    kbytes_per_sec: f32,
    avg_kbytes_per_sec: f32,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            stats: [FlowStat::default(); MAX_LATENT],
            current: 0,
            next_compute: 0.0,
            kbytes_per_sec: 0.0,
            avg_kbytes_per_sec: 0.0,
        }
    }
}

/// One channel between two peers (`netchan_t`).
pub struct Netchan {
    files: Box<dyn Files>,
    blocksize: usize,
    pub env: Env,
    /// What the owner still has to print or run. Almost always empty.
    pub log: Vec<Line>,
    /// `remote_address`, for the lines.
    pub addr: SocketAddrV4,
    /// The name of the client (`host_client->name`), for the lines about its fragments.
    pub name: String,
    /// `m_sendrescount != 0`: the client asked for the resource list. Only then may it send
    /// compressed messages when `sv_net_incoming_decompression` is 0.
    pub sendres: bool,
    /// `uploaddoneregistering`: the files that the server asked this client for are in. One more
    /// drops it.
    pub registered: bool,
    /// The bytes a second that the peer takes.
    pub rate: f64,
    /// The realtime until which the bytes sent so far fill the rate. Every packet counts.
    pub cleartime: f64,
    /// Name of the last file fragment received (`incomingfilename`).
    pub incoming_filename: String,
    /// Payload of the last `!`-named file fragment (`tempbuffer`).
    pub tempbuffer: Option<Vec<u8>>,
    outgoing_sequence: u32,
    incoming_sequence: u32,
    /// `net_drop`: the packets lost just before the last one `process` accepted.
    net_drop: i32,
    incoming_acknowledged: u32,
    incoming_reliable_acknowledged: u32,
    incoming_reliable_sequence: u32,
    reliable_sequence: u32,
    last_reliable_sequence: u32,
    message: Vec<u8>,
    message_overflowed: bool,
    reliable_buf: Vec<u8>,
    /// The fragment header of each stream in the reliable part: id, start and length.
    reliable_fragment: [Option<(u32, usize, usize)>; MAX_STREAMS],
    fragbufs: [Option<Batch>; MAX_STREAMS],
    waitlist: [VecDeque<Waiting>; MAX_STREAMS],
    incomingbufs: [Vec<FragBuf>; MAX_STREAMS],
    incomingready: [bool; MAX_STREAMS],
    frag_stats: [FragStats; MAX_STREAMS],
    /// The last 32 packet sizes of each direction, for Host_Stats_f.
    flow: [Flow; 2],
}

/// One fragment header of a received packet.
#[derive(Clone, Copy)]
struct Header {
    fragid: u32,
    offset: usize,
    length: usize,
}

impl Netchan {
    /// `blocksize` is what the engine gets from `pfnNetchan_Blocksize`. The owner sets `addr`
    /// and `rate`.
    pub fn new(files: impl Files + 'static, blocksize: usize) -> Self {
        assert!(blocksize > 0, "blocksize must be positive");
        Self {
            files: Box::new(files),
            blocksize,
            env: Env::default(),
            log: Vec::new(),
            addr: SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0),
            name: String::new(),
            sendres: false,
            registered: false,
            rate: DEFAULT_RATE,
            cleartime: 0.0,
            incoming_filename: String::new(),
            tempbuffer: None,
            outgoing_sequence: 1,
            incoming_sequence: 0,
            net_drop: 0,
            incoming_acknowledged: 0,
            incoming_reliable_acknowledged: 0,
            incoming_reliable_sequence: 0,
            reliable_sequence: 0,
            last_reliable_sequence: 0,
            message: Vec::new(),
            message_overflowed: false,
            reliable_buf: Vec::new(),
            reliable_fragment: [None; MAX_STREAMS],
            fragbufs: [None, None],
            waitlist: Default::default(),
            incomingbufs: Default::default(),
            incomingready: [false; MAX_STREAMS],
            frag_stats: Default::default(),
            flow: [Flow::default(), Flow::default()],
        }
    }

    /// The size of the fragments made from now on, what `pfnNetchan_Blocksize` would return
    /// when the next ones are made.
    pub fn set_blocksize(&mut self, blocksize: usize) {
        assert!(blocksize > 0, "blocksize must be positive");
        self.blocksize = blocksize;
    }

    /// `chan->message.cursize`: the bytes queued in the reliable message.
    pub fn message_len(&self) -> usize {
        self.message.len()
    }

    /// True once the reliable message has overflowed (the flag `write` sets).
    pub fn overflowed(&self) -> bool {
        self.message_overflowed
    }

    /// `chan->message.flags |= SIZEBUF_OVERFLOWED`: the channel is dropped at the next send.
    pub fn mark_overflowed(&mut self) {
        self.message_overflowed = true;
    }

    /// SZ_Clear on `chan->message`, which also clears the overflow flag.
    pub fn clear_message(&mut self) {
        self.message.clear();
        self.message_overflowed = false;
    }

    /// SZ_Write into `chan->message`. SZ_GetSpace on an overflow of the NET_MAX_PAYLOAD buffer
    /// clears it and sets the overflowed flag, and still advances cursize by the new length.
    /// SZ_Write then skips the copy while the flag is set, so the bytes are stale (zeros here);
    /// they are never sent, because the flag stops Transmit.
    pub fn write(&mut self, data: &[u8]) {
        if self.message.len() + data.len() > NET_MAX_PAYLOAD {
            self.message.clear();
            self.message_overflowed = true;
        }
        if self.message_overflowed {
            self.message.resize(self.message.len() + data.len(), 0);
        } else {
            self.message.extend_from_slice(data);
        }
    }

    /// The peer is never a loopback address.
    pub fn can_packet(&self) -> bool {
        self.cleartime < self.env.realtime
    }

    /// The sequence the next `transmit` writes in its header. A caller that keeps
    /// per-packet state keys it by this value.
    pub fn outgoing_sequence(&self) -> u32 {
        self.outgoing_sequence
    }

    /// `incoming_sequence`: the sequence of the last packet that passed `process`.
    /// The clc_move checksum and munge are keyed by it.
    pub fn incoming_sequence(&self) -> u32 {
        self.incoming_sequence
    }

    /// `incoming_acknowledged`: the last sequence of ours the client acked. The frame
    /// ring that SV_CalcPing and SV_ExecuteClientMessage read is keyed by it.
    pub fn incoming_acknowledged(&self) -> u32 {
        self.incoming_acknowledged
    }

    /// `net_drop`: how many packets were lost just before the last accepted one.
    /// SV_ParseMove starts its count of commands to replay from it.
    pub fn net_drop(&self) -> i32 {
        self.net_drop
    }

    /// Keeps what a move left of `net_drop` for a second message that came with the same packet.
    pub fn set_net_drop(&mut self, left: i32) {
        self.net_drop = left;
    }

    fn con(&mut self, line: String) {
        self.log.push(Line::Con(line));
    }

    fn dev(&mut self, line: String) {
        self.log.push(Line::Dev(line));
    }

    /// Queues the pending
    /// outgoing message, then `msg`, as normal fragment batches.
    pub fn create_fragments(&mut self, msg: &[u8]) {
        self.fragment_message();
        self.create_fragments_(msg);
    }

    /// Queues the pending outgoing message as a normal fragment batch. The overflow flag stays.
    fn fragment_message(&mut self) {
        let mut pending = std::mem::take(&mut self.message);
        self.create_fragments_(&pending);
        pending.clear();
        self.message = pending;
    }

    fn create_fragments_(&mut self, msg: &[u8]) {
        if msg.is_empty() {
            return;
        }
        // `cursize - 4` is unsigned: under four bytes it wraps and any output fits.
        let limit = (msg.len() as u32).wrapping_sub(4) as usize;
        let mut body = Vec::new();
        if !msg.starts_with(&BZ2_MAGIC) {
            body.extend_from_slice(&BZ2_MAGIC);
            if bz2_compress(msg, limit, &mut body) {
                self.dev(format!(
                    "Compressing split packet ({} -> {} bytes)",
                    msg.len(),
                    body.len() - 4
                ));
            } else {
                body.clear();
            }
        }
        if body.is_empty() {
            body.extend_from_slice(msg);
        }
        let size = body.len();
        let batch = Batch::new("", Vec::new(), Body::Bytes(body), size, self.blocksize)
            .expect("without a header every size splits");
        self.waitlist[FRAG_NORMAL_STREAM].push_back(Waiting::Ready(batch));
    }

    /// Queues a file on the file stream. It is measured, compressed and split when its turn
    /// comes. Returns false when it is missing, empty or too large.
    pub fn create_file_fragments(&mut self, filename: &str) -> bool {
        if self.is_file_transfer_active(filename) {
            return true;
        }
        let Some(size) = self.files.find(filename).and_then(|file| file.size()) else {
            return false;
        };
        if size == 0 || size as u32 as f32 > self.env.sv_filetransfermaxsize {
            return false;
        }
        let name = truncate_name(&filename.raw(), MAX_PATH);
        self.waitlist[FRAG_FILE_STREAM].push_back(Waiting::File(name));
        true
    }

    /// Returns None when the file cannot be sent. The bytes of each piece are read when it goes
    /// out.
    fn open_file(&mut self, filename: &str) -> Option<Batch> {
        let Some((file, size)) = self
            .files
            .find(filename)
            .and_then(|file| file.size().map(|size| (file, size)))
        else {
            self.con(format!("Warning:  Unable to open {filename} for transfer"));
            return None;
        };
        if size as f32 > self.env.sv_filetransfermaxsize {
            self.con(format!(
                "Warning:  File {filename} is too big to transfer from host {}",
                self.addr
            ));
            return None;
        }
        let packed_name = format!("{filename}.ztmp");
        let packed = self
            .files
            .find(&packed_name)
            .filter(|packed| packed.time() >= file.time())
            .and_then(|packed| packed.size().map(|size| (packed, size)))
            .or_else(|| self.pack_file(filename, &file, size, &packed_name));
        let compressed = packed.is_some();
        let (file, packed_size) = packed.unwrap_or((file, size));
        let header = file_header(filename, compressed, size);
        let batch = Batch::new(
            filename,
            header,
            Body::File(file),
            packed_size,
            self.blocksize,
        );
        if batch.is_none() {
            self.con(format!("Warning:  Unable to open {filename} for transfer"));
        }
        batch
    }

    /// Writes the compressed copy of a file, if `sv_filetransfercompression` is on and the copy
    /// is not larger.
    fn pack_file(
        &mut self,
        filename: &str,
        file: &Arc<dyn FileSource>,
        size: usize,
        packed_name: &str,
    ) -> Option<(Arc<dyn FileSource>, usize)> {
        if self.env.sv_filetransfercompression == 0.0 {
            return None;
        }
        let data = file.read_all().ok()?;
        let mut packed = Vec::new();
        if !bz2_compress(&data, data.len(), &mut packed) {
            return None;
        }
        let target = self.files.target(packed_name);
        fs::write(&target, &packed).ok()?;
        self.dev(format!(
            "Creating compressed version of file {filename} ({size} -> {})",
            packed.len()
        ));
        Some((Arc::new(target), packed.len()))
    }

    pub fn create_file_fragments_from_buffer(&mut self, filename: &str, data: &[u8]) -> bool {
        if data.is_empty() {
            return false;
        }
        if self.is_file_transfer_active(filename) {
            return true;
        }
        let Some(batch) = self.buffer_batch(filename, &Packed::new(data, true), self.blocksize)
        else {
            return false;
        };
        self.waitlist[FRAG_FILE_STREAM].push_back(Waiting::Ready(batch));
        true
    }

    fn buffer_batch(&mut self, filename: &str, file: &Packed, chunk: usize) -> Option<Batch> {
        let sent = file.bytes.len();
        if file.compressed {
            self.dev(format!(
                "Compressed {filename} for transmission ({} -> {sent})",
                file.size
            ));
        }
        let header = file_header(filename, file.compressed, file.size);
        let body = Body::Shared(file.bytes.clone());
        Batch::new(filename, header, body, sent, chunk)
    }

    /// The first half of `create_file_fragments_from_buffer`: the file takes its place in the
    /// queue, and `supply` brings the bytes when its turn comes.
    pub fn queue_buffer(&mut self, filename: &str) {
        let name = truncate_name(&filename.raw(), MAX_PATH);
        self.waitlist[FRAG_FILE_STREAM].push_back(Waiting::Buffer(name, self.blocksize));
    }

    /// The next file, when it waits for its bytes.
    pub fn wanted_buffer(&self) -> Option<&str> {
        match self.waitlist[FRAG_FILE_STREAM].front() {
            Some(Waiting::Buffer(name, _)) => Some(name),
            _ => None,
        }
    }

    /// Gives the `wanted_buffer` its bytes. Without any it leaves the queue.
    pub fn supply(&mut self, file: Option<&Packed>) {
        let queue = &mut self.waitlist[FRAG_FILE_STREAM];
        let Some(Waiting::Buffer(name, chunk)) =
            queue.pop_front_if(|w| matches!(w, Waiting::Buffer(..)))
        else {
            return;
        };
        if let Some(batch) = file.and_then(|file| self.buffer_batch(&name, file, chunk)) {
            self.waitlist[FRAG_FILE_STREAM].push_front(Waiting::Ready(batch));
        }
    }

    /// How many files still wait for their bytes.
    pub fn buffers_waiting(&self) -> usize {
        let waiting = self.waitlist[FRAG_FILE_STREAM].iter();
        let buffers = waiting.filter(|w| matches!(w, Waiting::Buffer(..)));
        buffers.count()
    }

    /// True when the file
    /// is the batch being sent or one that is waiting.
    pub fn is_file_transfer_active(&self, filename: &str) -> bool {
        let sending = self.fragbufs[FRAG_FILE_STREAM].iter().map(|b| &b.name);
        let waiting = self.waitlist[FRAG_FILE_STREAM].iter().map(|w| match w {
            Waiting::Ready(batch) => &batch.name,
            Waiting::File(name) | Waiting::Buffer(name, _) => name,
        });
        sending
            .chain(waiting)
            .any(|name| name.eq_ignore_ascii_case(filename))
    }

    /// Moves the next waiting batch of
    /// each stream into the active slot when the slot is empty. A file that cannot be sent is
    /// dropped, and the next one has its turn in the next call.
    pub fn frag_send(&mut self) {
        for i in 0..MAX_STREAMS {
            if self.fragbufs[i].is_some() {
                continue;
            }
            if matches!(self.waitlist[i].front(), Some(Waiting::Buffer(..))) {
                continue;
            }
            let batch = match self.waitlist[i].pop_front() {
                None | Some(Waiting::Buffer(..)) => continue,
                Some(Waiting::Ready(batch)) => Some(batch),
                Some(Waiting::File(name)) => self.open_file(&name),
            };
            self.fragbufs[i] = batch.filter(|batch| !batch.done());
        }
    }

    /// Returns the packet to send, or
    /// `None` when the outgoing message overflowed (nothing is sent). `data` is left out when it
    /// does not fit.
    pub fn transmit(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.message_overflowed {
            self.con(format!("{}:Outgoing message overflow", self.addr));
            return None;
        }
        let resending = self.incoming_acknowledged > self.last_reliable_sequence
            && self.incoming_reliable_acknowledged != self.reliable_sequence;
        let mut send_reliable = resending;
        if self.reliable_buf.is_empty() {
            send_reliable |= self.build_reliable();
        }

        let with_fragments = send_reliable && self.reliable_fragment.iter().any(Option::is_some);
        let sequence = self.outgoing_sequence;
        let w1 = sequence | u32::from(send_reliable) << 31 | u32::from(with_fragments) << 30;
        let w2 = self.incoming_sequence | (self.incoming_reliable_sequence << 31);
        self.outgoing_sequence += 1;

        // The sequences, and two fragment headers.
        let most = 8 + 2 * 9 + self.reliable_buf.len() + data.len();
        let mut packet = Vec::with_capacity(most.clamp(16, MAX_UDP_PACKET));
        packet.extend_from_slice(&w1.to_le_bytes());
        packet.extend_from_slice(&w2.to_le_bytes());
        if with_fragments {
            for fragment in self.reliable_fragment {
                let Some((fragid, start, length)) = fragment else {
                    packet.push(0);
                    continue;
                };
                packet.push(1);
                packet.extend_from_slice(&fragid.to_le_bytes());
                packet.extend_from_slice(&(start as u16).to_le_bytes());
                packet.extend_from_slice(&(length as u16).to_le_bytes());
            }
        }
        if send_reliable {
            packet.extend_from_slice(&self.reliable_buf);
            self.last_reliable_sequence = sequence;
        }
        let max_send_size = if resending {
            MAX_ROUTEABLE_PACKET
        } else {
            MAX_UDP_PACKET
        };
        if max_send_size >= packet.len() + data.len() {
            packet.extend_from_slice(data);
        } else {
            self.dev("Netchan_Transmit:  Unreliable would overfow, ignoring".into());
        }
        if packet.len() < 16 {
            packet.resize(16, SVC_NOP);
        }
        self.record_flow(FLOW_OUTGOING, packet.len());
        com_munge2(&mut packet[8..], sequence as u8 as i32);

        let rate = (1.0 / self.env.lan_rate.unwrap_or(self.rate)) as f32;
        if self.cleartime < self.env.realtime {
            self.cleartime = self.env.realtime;
        }
        // The x87 unit of the engine's build keeps the product in full.
        self.cleartime += (packet.len() + UDP_HEADER_SIZE) as f64 * f64::from(rate);

        if self.env.net_showpackets != 0.0 && self.env.net_showpackets != 2.0 {
            self.con(format!(
                " s --> sz={} seq={sequence} ack={} rel={} tm={:.6}",
                packet.len(),
                self.incoming_sequence,
                i32::from(send_reliable),
                self.env.time as f32
            ));
        }
        Some(packet)
    }

    /// First half of Netchan_Transmit: when no reliable batch is awaiting an
    /// ack, starts the next one from the queues. Returns true when it did.
    fn build_reliable(&mut self) -> bool {
        if self.message.len() > MAX_MSGLEN {
            self.fragment_message();
        }
        self.frag_send();
        let mut send_from_regular = !self.message.is_empty();
        if send_from_regular && self.fragbufs[FRAG_NORMAL_STREAM].is_some() {
            send_from_regular = false;
            if self.message.len() > MAX_RELIABLE_PAYLOAD {
                self.fragment_message();
            }
        }

        self.reliable_fragment = [None; MAX_STREAMS];
        let send_reliable = send_from_regular || self.fragbufs.iter().any(Option::is_some);
        if send_reliable {
            self.reliable_sequence ^= 1;
        }
        if send_from_regular {
            std::mem::swap(&mut self.reliable_buf, &mut self.message);
        }

        for i in 0..MAX_STREAMS {
            let Some(batch) = &mut self.fragbufs[i] else {
                continue;
            };
            let start = self.reliable_buf.len();
            if start + batch.next_size() >= MAX_RELIABLE_PAYLOAD {
                continue;
            }
            let fragid = batch.send_next(&mut self.reliable_buf);
            if batch.done() {
                self.fragbufs[i] = None;
            }
            self.reliable_fragment[i] = Some((fragid, start, self.reliable_buf.len() - start));
        }
        send_reliable
    }

    /// The owner has compared the
    /// remote address. On success `msg` holds the payload, where `readcount` is past the fragment
    /// headers and the fragment bytes are removed. Returns false for packets that are stale,
    /// duplicated, malformed or leave no payload. Their fragments may have completed a message,
    /// so the owner asks `incoming_ready` either way.
    pub fn process(&mut self, msg: &mut NetMessage) -> bool {
        msg.readcount = 0;
        let (Some(w1), Some(w2)) = (msg.read_long(), msg.read_long()) else {
            return false;
        };
        // Bit 30 of the ack asks for a mod hook that is not set here.
        if w2 & 0x4000_0000 != 0 {
            return false;
        }
        let reliable_message = w1 >> 31;
        let reliable_ack = w2 >> 31;
        com_unmunge2(&mut msg.data[8..], (w1 & 0xff) as i32);

        let mut fragments = [None; MAX_STREAMS];
        let with_fragments = w1 & (1 << 30) != 0;
        if with_fragments {
            match read_fragment_headers(msg) {
                Some(headers) => fragments = headers,
                None => return false,
            }
        }

        let sequence = w1 & 0x3fff_ffff;
        let sequence_ack = w2 & 0x3fff_ffff;
        if self.env.net_showpackets != 0.0 && self.env.net_showpackets != 3.0 {
            self.con(format!(
                " s <-- sz={} seq={sequence} ack={sequence_ack} rel={reliable_message} tm={:.6}",
                msg.data.len(),
                self.env.time
            ));
        }
        let show_drop = self.env.net_showdrop != 0.0;
        if sequence <= self.incoming_sequence {
            if show_drop {
                let kind = if sequence == self.incoming_sequence {
                    "duplicate"
                } else {
                    "out of order"
                };
                self.con(format!(
                    "{}:{kind} packet {sequence} at {}",
                    self.addr, self.incoming_sequence
                ));
            }
            return false;
        }

        // Dropped packets don't keep the message from being used.
        self.net_drop = sequence.wrapping_sub(self.incoming_sequence.wrapping_add(1)) as i32;
        if self.net_drop > 0 && show_drop {
            self.con(format!(
                "{}:Dropped {} packets at {sequence}",
                self.addr, self.net_drop
            ));
        }

        if reliable_ack == self.reliable_sequence && sequence_ack >= self.last_reliable_sequence {
            self.reliable_buf.clear();
        }
        self.incoming_sequence = sequence;
        self.incoming_acknowledged = sequence_ack;
        self.incoming_reliable_acknowledged = reliable_ack;
        self.incoming_reliable_sequence ^= reliable_message;
        self.record_flow(FLOW_INCOMING, msg.data.len());

        if with_fragments {
            let mut removed = 0;
            for (i, fragment) in fragments.into_iter().enumerate() {
                let Some(Header {
                    fragid,
                    offset,
                    length,
                }) = fragment
                else {
                    continue;
                };
                let start = msg.readcount + offset - removed;
                if fragid != 0 {
                    self.keep_fragment(i, fragid, &msg.data[start..start + length]);
                }
                // Remove this fragment's bytes, so the rest of the payload is contiguous.
                msg.data.drain(start..start + length);
                removed += length;
            }
            if msg.data.len() <= 16 {
                return false;
            }
        }
        true
    }

    /// The received and sent `avgkbytespersec` values that `GetStatsString` sums.
    pub fn flow_kbytes_per_sec(&self) -> (f32, f32) {
        (
            self.flow[FLOW_INCOMING].avg_kbytes_per_sec,
            self.flow[FLOW_OUTGOING].avg_kbytes_per_sec,
        )
    }

    /// The original engine deliberately carries `bytes` and `faccumulatedtime` through its two
    /// directions; retaining that order also retains its first-window results.
    fn record_flow(&mut self, direction: usize, size: usize) {
        let flow = &mut self.flow[direction];
        let at = (flow.current & (MAX_LATENT as i32 - 1)) as usize;
        flow.stats[at] = FlowStat {
            size: (size + UDP_HEADER_SIZE) as i32,
            time: self.env.realtime,
        };
        flow.current += 1;

        let mut bytes = 0i32;
        let mut accumulated = 0.0f32;
        for flow in &mut self.flow {
            if self.env.realtime - flow.next_compute < 0.1 {
                continue;
            }
            flow.next_compute = self.env.realtime + 0.1;
            let start = flow.current - 1;
            for offset in 0..(MAX_LATENT - 1) as i32 {
                let previous = flow.stats[((start - offset) & (MAX_LATENT as i32 - 1)) as usize];
                let stat = flow.stats[((start - offset - 1) & (MAX_LATENT as i32 - 1)) as usize];
                accumulated = (f64::from(accumulated) + (previous.time - stat.time)) as f32;
                bytes += stat.size;
            }
            flow.kbytes_per_sec = if accumulated == 0.0 {
                0.0
            } else {
                bytes as f32 / accumulated / 1024.0
            };
            flow.avg_kbytes_per_sec = (f64::from(flow.avg_kbytes_per_sec) * (2.0 / 3.0)
                + f64::from(flow.kbytes_per_sec) * (1.0 / 3.0))
                as f32;
        }
    }

    /// Stores a received fragment. The stream is ready once it holds as many as the message has.
    /// for a server, which has nothing to retry.
    fn keep_fragment(&mut self, stream: usize, fragid: u32, data: &[u8]) {
        let list = &mut self.incomingbufs[stream];
        if let Some(buf) = find_or_insert(list, fragid, MAX_FRAGMENTS[stream] + 1) {
            buf.data.clear();
            buf.data.extend_from_slice(data);
        }
        if list.len() == frag_getcount(fragid) as usize {
            self.incomingready[stream] = true;
        }
    }

    pub fn incoming_ready(&self) -> bool {
        self.incomingready.iter().any(|&r| r)
    }

    /// Joins the completed
    /// normal batch into `msg` and unpacks it when it starts with the BZ2 magic.
    pub fn copy_normal_fragments(&mut self, msg: &mut NetMessage) -> bool {
        if !std::mem::take(&mut self.incomingready[FRAG_NORMAL_STREAM]) {
            return false;
        }
        let frags = std::mem::take(&mut self.incomingbufs[FRAG_NORMAL_STREAM]);
        msg.clear();
        let mut overflowed = false;
        for f in &frags {
            if msg.data.len() + f.data.len() <= NET_MAX_PAYLOAD {
                msg.data.extend_from_slice(&f.data);
            } else {
                overflowed = true;
            }
        }
        if overflowed {
            self.con(format!(
                "Netchan_CopyNormalFragments: Incoming overflowed from {}",
                self.name
            ));
            msg.clear();
            return false;
        }
        if !msg.data.starts_with(&BZ2_MAGIC) {
            return true;
        }
        if !self.may_decompress("normal") {
            return false;
        }
        let max = c_int(self.env.decompression_max_size).clamp(16, 65536) as usize;
        let packed = &msg.data[BZ2_MAGIC.len()..];
        let plain = bz2_decompress(packed, max)
            .filter(|out| self.validate_decompress(FRAG_NORMAL_STREAM, packed.len(), out.len()));
        let Some(plain) = plain else {
            self.log.push(Line::Drop(MALFORMED));
            msg.clear();
            return false;
        };
        msg.data = plain;
        true
    }

    /// With `sv_net_incoming_decompression` 0, compressed data is expected only after the client
    /// asked for the resource list.
    fn may_decompress(&mut self, kind: &str) -> bool {
        let allowed = self.env.decompression != 0.0 || self.sendres;
        if !allowed {
            self.dev(format!(
                "{}:Incoming compressed {kind} fragment disallowed from {}",
                self.addr, self.name
            ));
        }
        allowed
    }

    /// Joins the completed file
    /// batch, unpacks it when the header says bz2, then keeps a `!`-named
    /// payload in `tempbuffer` or writes the file. A dedicated server never writes a file.
    pub fn copy_file_fragments(&mut self, msg: &mut NetMessage) -> bool {
        if !self.incomingready[FRAG_FILE_STREAM] {
            return false;
        }
        if self.registered {
            self.log.push(Line::Drop(UNREQUESTED));
            return false;
        }
        // A ready stream has at least one fragment.
        msg.clear();
        msg.data
            .extend_from_slice(&self.incomingbufs[FRAG_FILE_STREAM][0].data);
        let filename = truncate_name(msg.read_string(), MAX_PATH);
        let compressor = truncate_name(msg.read_string(), 32);
        let uncompressed_size = msg.read_long().unwrap_or(u32::MAX);

        let customization = filename.starts_with('!');
        let refused = if uncompressed_size as usize > NET_MAX_PAYLOAD {
            Some(format!(
                "Received too large file (size={uncompressed_size})\nFlushing input queue"
            ))
        } else if filename.is_empty() {
            Some("File fragment received with no filename\nFlushing input queue".into())
        } else if filename.contains("..") {
            Some("File fragment received with relative path, ignoring".into())
        } else if !customization && !is_safe_file_to_download(&filename) {
            Some("File fragment received with bad path, ignoring".into())
        } else if !customization && self.env.dedicated {
            Some("File fragment received with bad path, ignoring (2)".into())
        } else {
            None
        };
        if let Some(line) = refused {
            self.con(line);
            self.flush_incoming(FRAG_FILE_STREAM, msg);
            return false;
        }
        self.incoming_filename.clone_from(&filename);
        if !customization && self.files.find(&filename).is_some() {
            self.con(format!("Can't download {filename}, already exists"));
            self.flush_incoming(FRAG_FILE_STREAM, msg);
            return true;
        }

        let frags = std::mem::take(&mut self.incomingbufs[FRAG_FILE_STREAM]);
        self.incomingready[FRAG_FILE_STREAM] = false;
        let mut buffer = Vec::with_capacity(frags.iter().map(|f| f.data.len()).sum());
        buffer.extend_from_slice(&msg.data[msg.readcount..]);
        for f in &frags[1..] {
            buffer.extend_from_slice(&f.data);
        }

        if compressor.eq_ignore_ascii_case("bz2") {
            if !self.may_decompress("file") {
                return false;
            }
            // The engine's clamp tests the upper bound first, so a limit under 16 holds.
            let max = self.env.decompression_max_size as i64 as u32;
            let max = if uncompressed_size > max {
                max
            } else {
                uncompressed_size.max(16)
            };
            let plain = bz2_decompress(&buffer, max as usize)
                .filter(|out| self.validate_decompress(FRAG_FILE_STREAM, buffer.len(), out.len()));
            let Some(plain) = plain else {
                self.log.push(Line::Drop(MALFORMED));
                msg.clear();
                return false;
            };
            self.dev(format!(
                "Decompressing file {filename} ({} -> {})",
                buffer.len(),
                plain.len()
            ));
            buffer = plain;
        }

        if customization {
            if self.tempbuffer.replace(buffer).is_some() {
                self.dev("Netchan_CopyFragments:  Freeing holdover tempbuffer".into());
            }
        } else {
            let path = self.files.target(&filename);
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if fs::write(&path, &buffer).is_err() {
                self.con(format!("File open failed {filename}"));
                self.flush_incoming(FRAG_FILE_STREAM, msg);
                return false;
            }
            self.con(format!("COM_WriteFile: {filename}"));
        }
        msg.clear();
        true
    }

    /// Returns false for a client that too often sends messages which unpack to far more than
    /// their size.
    fn validate_decompress(&mut self, stream: usize, packed: usize, plain: usize) -> bool {
        if self.env.decompression_max_ratio <= 0.0 || packed >= plain {
            return true;
        }
        // The x87 unit of the engine's build divides in full, and the result is stored as a float.
        let ratio = ((plain - packed) as f64 / plain as f64 * 100.0) as f32;
        if ratio < self.env.decompression_max_ratio {
            return true;
        }
        self.bound_decompression_cvars();

        let max = self.env.decompression_max_failures;
        let stats = &mut self.frag_stats[stream];
        if stats.count as f32 >= max {
            // The oldest times make room. `max` is 1 to 10.
            let keep = (max - 1.0) as usize;
            let mut i = 0;
            while (i as f32) < max - 1.0 && i + 1 < NET_DECOMPRESS_MAX_TIMES {
                stats.times[i] = stats.times[i + 1];
                i += 1;
            }
            stats.count = keep;
        }
        stats.count = stats.count.min(NET_DECOMPRESS_MAX_TIMES - 1);
        stats.times[stats.count] = self.env.realtime as f32;
        stats.count += 1;
        let window = f64::from(self.env.decompression_min_failuretime);
        let recent = stats.times[..stats.count]
            .iter()
            .filter(|&&time| self.env.realtime - f64::from(time) <= window)
            .count();
        if (recent as f32) < self.env.decompression_min_failures {
            return true;
        }
        self.dev(format!(
            "{}:Incoming abnormal uncompressed size with ratio {ratio:.2} from {}",
            self.addr, self.name
        ));
        let punish = self.env.decompression_punish;
        if punish >= 0.0 {
            self.dev(format!(
                "{}:Banned for malformed/abnormal bzip2 fragments from {}",
                self.addr, self.name
            ));
            self.log.push(Line::Command(format!(
                "addip {punish:.1} {}",
                self.addr.ip()
            )));
        }
        false
    }

    fn bound_decompression_cvars(&mut self) {
        const MAX: f32 = NET_DECOMPRESS_MAX_TIMES as f32;
        const MIN_FAILURES: &str = "sv_net_incoming_decompression_min_failures";
        const MAX_FAILURES: &str = "sv_net_incoming_decompression_max_failures";
        let Self { env, log, .. } = self;
        let set = |log: &mut Vec<Line>, name, var: &mut f32, value: f32| {
            *var = value;
            log.push(Line::SetCvar(name, value));
        };
        let min = &mut env.decompression_min_failures;
        if *min < 1.0 || *min > MAX {
            let value = min.clamp(1.0, MAX);
            set(log, MIN_FAILURES, min, value);
        }
        let max = &mut env.decompression_max_failures;
        if *max < 1.0 || *max > MAX {
            let value = max.clamp(1.0, MAX);
            set(log, MAX_FAILURES, max, value);
        }
        if *max < *min {
            let old = max.trunc();
            set(log, MAX_FAILURES, max, *min);
            set(log, MIN_FAILURES, min, old);
        }
        let time = &mut env.decompression_min_failuretime;
        if *time <= 0.0 {
            set(
                log,
                "sv_net_incoming_decompression_min_failuretime",
                time,
                0.1,
            );
        }
    }

    /// Drops every fragment batch, waiting or in flight, and the pending reliable
    /// data. A reliable batch that was still unacked flips the reliable sequence
    /// so the peer cannot mistake a resend for the new one. Also clears the rate. A client that
    /// clears its own channel must stop reading its message, which is gone in the engine.
    pub fn clear(&mut self) {
        self.clear_fragments();
        if !self.reliable_buf.is_empty() {
            // The engine prints the length where the text says sequence.
            self.dev(format!(
                "Netchan_Clear: reliable length not 0, reliable_sequence: {}, \
                 incoming_reliable_acknowledged: {}",
                self.reliable_buf.len(),
                self.incoming_reliable_acknowledged
            ));
            self.reliable_sequence ^= 1;
            self.reliable_buf.clear();
        }
        self.cleartime = 0.0;
        self.reliable_fragment = [None; MAX_STREAMS];
        self.tempbuffer = None;
    }

    fn clear_fragments(&mut self) {
        for i in 0..MAX_STREAMS {
            self.waitlist[i].clear();
            self.fragbufs[i] = None;
            self.incomingbufs[i].clear();
            self.incomingready[i] = false;
        }
    }

    /// for one stream. `msg` is the message of this channel's client.
    fn flush_incoming(&mut self, stream: usize, msg: &mut NetMessage) {
        msg.clear();
        self.incomingbufs[stream].clear();
        self.incomingready[stream] = false;
    }
}

/// The reason in SV_DropClient for a compressed message that does not unpack.
const MALFORMED: &str = "Malformed/abnormal compressed data";
const UNREQUESTED: &str = "Too many customization have been uploaded (unrequested customization)";

/// `(int)f` on x86: INT_MIN for what does not fit.
fn c_int(f: f32) -> i32 {
    if (-2_147_483_648.0..2_147_483_648.0).contains(&f) {
        f as i32
    } else {
        i32::MIN
    }
}

/// A file from memory as it goes out. Many channels can send the same one.
#[derive(Clone, Debug)]
pub struct Packed {
    bytes: Arc<[u8]>,
    pub compressed: bool,
    size: usize,
}

impl Packed {
    /// `compress`: whether to make the file smaller, where that works.
    pub fn new(data: &[u8], compress: bool) -> Self {
        let mut body = Vec::new();
        let compressed = compress && bz2_compress(data, data.len(), &mut body);
        Self {
            bytes: if compressed { body.into() } else { data.into() },
            compressed,
            size: data.len(),
        }
    }
}

/// What the first fragment of a file starts with: the name, the compressor and the size.
fn file_header(filename: &str, compressed: bool, size: usize) -> Vec<u8> {
    let compressor: &[u8] = if compressed {
        b"\0bz2\0"
    } else {
        b"\0uncompressed\0"
    };
    [&*filename.raw(), compressor, &(size as u32).to_le_bytes()].concat()
}

/// Reads the headers of the fragments of a packet.
/// Returns None when one is cut short or outside of its limits, so each fragment is inside the
/// packet and they do not overlap.
fn read_fragment_headers(msg: &mut NetMessage) -> Option<[Option<Header>; MAX_STREAMS]> {
    let mut headers = [None; MAX_STREAMS];
    for header in &mut headers {
        if msg.read_byte()? != 0 {
            *header = Some(Header {
                fragid: msg.read_long()?,
                offset: usize::try_from(msg.read_short()?).ok()?,
                length: usize::try_from(msg.read_short()?).ok()?,
            });
        }
    }
    let mut end = 0;
    for (header, max) in headers.iter().zip(MAX_FRAGMENTS) {
        let Some(h) = header else { continue };
        let count = frag_getcount(h.fragid);
        if count as usize > max
            || frag_getid(h.fragid) > count
            || h.length == 0
            || h.length > FRAGMENT_MAX_SIZE
            || h.offset < end
        {
            return None;
        }
        end = h.offset + h.length;
        if msg.readcount + end > msg.data.len() {
            return None;
        }
    }
    Some(headers)
}

/// Reads `size` bytes at `offset` of `path` to the end of `out`. What cannot be read is zeros,
/// which is what the engine then has in its buffer.
fn read_path_piece(path: &std::path::Path, offset: usize, size: usize, out: &mut Vec<u8>) {
    let start = out.len();
    out.resize(start + size, 0);
    if let Ok(mut f) = File::open(path) {
        if f.seek(SeekFrom::Start(offset as u64)).is_ok() {
            let mut rest = &mut out[start..];
            while let Ok(n @ 1..) = f.read(rest) {
                rest = &mut rest[n..];
            }
        }
    }
}

/// BZ2_bzBuffToBuffDecompress: unpacks one stream of at most `max` bytes. None on an error or
/// when it is longer.
fn bz2_decompress(input: &[u8], max: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(max);
    // The engine asks for the algorithm that saves memory, which takes four times as long for
    // the same bytes. A vector may have more room than asked for.
    let status = Decompress::new(false).decompress_vec(input, &mut out);
    (matches!(status, Ok(Status::StreamEnd)) && out.len() <= max).then_some(out)
}

/// BZ2_bzBuffToBuffCompress at level 9, verbosity 0 and work factor 30. Adds the stream to
/// `out`; false when it is longer than `max`.
///
/// Level 9 clears 900 KB blocks, which takes longer than the compression of a join message.
/// An input that fits one 100 KB block gives the same stream at level 1, except for the
/// level digit in the header, so it is compressed at level 1 and the digit is set to 9.
fn bz2_compress(input: &[u8], max: usize, out: &mut Vec<u8>) -> bool {
    /// A level 1 block holds 99,981 bytes, and the run-length step before it can grow the
    /// input by a quarter.
    const ONE_BLOCK: usize = 79_000;
    if input.len() > ONE_BLOCK {
        return bz2_at_level(input, 9, max, out);
    }
    let start = out.len();
    if !bz2_at_level(input, 1, max, out) {
        return false;
    }
    // "BZh1"
    out[start + 3] = b'9';
    true
}

fn bz2_at_level(input: &[u8], level: u32, max: usize, out: &mut Vec<u8>) -> bool {
    let start = out.len();
    // The longest stream for an input, from the manual of bzip2.
    out.reserve_exact(max.min(input.len() + input.len() / 100 + 600));
    let status =
        Compress::new(Compression::new(level), 30).compress_vec(input, out, Action::Finish);
    matches!(status, Ok(Status::StreamEnd)) && out.len() - start <= max
}

/// Case-insensitive, as the original code lowercases the name first. A name with `!` is a
/// customization, not a file.
pub fn is_safe_file_to_download(filename: &str) -> bool {
    if filename.starts_with('!') {
        return true;
    }
    let name = filename.raw();
    let name = &name[..name.len().min(MAX_PATH - 1)];
    let has = |needle: &str| {
        name.windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(&needle.raw()))
    };

    let Some(first) = name.iter().position(|&b| b == b'.') else {
        return false;
    };
    let last = name.iter().rposition(|&b| b == b'.');
    let rejected = name.first() == Some(&b'/')
        || has("\\")
        || has(":")
        // The fixed engine leaves this out, as the one dot below covers it.
        || has("..")
        || has("~")
        || last != Some(first)
        || name.len() - first != 4
        || has("halflife.wad")
        || has("pak0.pak")
        || has("xeno.wad")
        // The extension is one of these, not merely a name that has one in it.
        || [
            ".cfg", ".lst", ".exe", ".vbs", ".com", ".bat", ".dll", ".ini", ".log", ".sys",
        ]
        .iter()
        .any(|ext| name[first..].eq_ignore_ascii_case(&ext.raw()));
    !rejected
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chan(blocksize: usize) -> Netchan {
        Netchan::new(PathBuf::from("."), blocksize)
    }

    /// The fragments that a packet's header names, by stream: id, count and bytes.
    fn sent(chan: &mut Netchan) -> [Option<(u32, u32, Vec<u8>)>; MAX_STREAMS] {
        let mut msg = NetMessage::new(chan.transmit(&[]).expect("packet"));
        let w1 = msg.read_long().expect("sequence");
        msg.read_long().expect("ack");
        com_unmunge2(&mut msg.data[8..], (w1 & 0xff) as i32);
        if w1 & (1 << 30) == 0 {
            return [None, None];
        }
        let headers = read_fragment_headers(&mut msg).expect("valid");
        headers.map(|h| {
            h.map(|h| {
                let start = msg.readcount + h.offset;
                let data = msg.data[start..start + h.length].to_vec();
                (frag_getid(h.fragid), frag_getcount(h.fragid), data)
            })
        })
    }

    /// Acks everything that `chan` sent.
    fn ack(chan: &mut Netchan) {
        chan.reliable_buf.clear();
    }

    fn stream(input: &[u8], level: u32) -> Vec<u8> {
        let mut out = Vec::new();
        assert!(bz2_at_level(input, level, usize::MAX, &mut out));
        out
    }

    /// An empty folder for one test.
    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("netchan-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    /// Clients get the bytes the original sends: the stream is the level 9 stream, also for runs of
    /// four equal bytes, which the run-length step grows the most.
    #[test]
    fn bz2_stream_is_the_level_9_stream() {
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as u8
        };
        for len in [0, 1, 2169, 19_290, 65_536, 79_000, 79_001, 250_000] {
            let runs: Vec<u8> = (0..len).map(|i| (i / 4) as u8).collect();
            let text: Vec<u8> = b"models/player.mdl\0"
                .iter()
                .copied()
                .cycle()
                .take(len)
                .collect();
            let random: Vec<u8> = (0..len).map(|_| noise()).collect();
            for input in [runs, text, random] {
                let mut out = Vec::new();
                assert!(bz2_compress(&input, usize::MAX, &mut out));
                assert!(out == stream(&input, 9), "{len} bytes");
            }
        }
    }

    #[test]
    fn fragid_round_trip() {
        let id = make_fragid(7, 300);
        assert_eq!(frag_getid(id), 7);
        assert_eq!(frag_getcount(id), 300);
    }

    /// Netchan_UpdateFlow stores the UDP header with each sample and carries its sum into the
    /// second direction, as the C loop's variables deliberately do.
    #[test]
    fn flow_uses_the_last_packet_window_and_the_source_shared_accumulator() {
        let mut chan = chan(1024);
        chan.env.realtime = 0.1;
        chan.record_flow(FLOW_OUTGOING, 1024);
        chan.env.realtime = 0.31;
        chan.record_flow(FLOW_OUTGOING, 1024);

        let (incoming, outgoing) = chan.flow_kbytes_per_sec();
        // the original engine's float stores give this value after the outgoing flow's 31-sample
        // window, then the shared bytes/time accumulator makes the incoming average identical.
        let expected = f32::from_bits(0x3f8d_65d9);
        assert_eq!(outgoing.to_bits(), expected.to_bits());
        assert_eq!(incoming, outgoing);
    }

    #[test]
    fn clear_drops_pending_reliable_and_flips_sequence() {
        let mut chan = chan(1024);
        chan.env.realtime = 5.0;
        chan.create_fragments(&vec![7u8; 4000]);
        chan.create_fragments(&vec![8u8; 4000]);
        chan.transmit(&[]).expect("packet");
        assert!(!chan.can_packet());
        let before = chan.reliable_sequence;
        chan.tempbuffer = Some(vec![1]);
        chan.log.clear();
        chan.clear();
        assert_eq!(chan.reliable_sequence, before ^ 1);
        assert!(chan.tempbuffer.is_none());
        assert!(chan.can_packet(), "the rate is free");
        assert_eq!(sent(&mut chan), [None, None]);
        assert_eq!(chan.log.len(), 1, "{:?}", chan.log);

        // No reliable data pending: the sequence stays.
        let seq = chan.reliable_sequence;
        chan.clear();
        assert_eq!(chan.reliable_sequence, seq);
    }

    /// An ack past the reliable message clears it, also when the acks between were lost.
    #[test]
    fn an_ack_that_jumps_clears_the_reliable_message() {
        let mut chan = chan(1024);
        chan.transmit(&[]).expect("packet");
        chan.transmit(&[]).expect("packet");
        chan.write(&[7; 8]);
        chan.transmit(&[]).expect("packet");
        assert_eq!(chan.reliable_buf.len(), 8);
        // Sequence 1 of the client acks 3, with our reliable bit.
        let mut packet = Vec::new();
        packet.extend_from_slice(&1u32.to_le_bytes());
        packet.extend_from_slice(&(3 | chan.reliable_sequence << 31).to_le_bytes());
        packet.resize(16, SVC_NOP);
        com_munge2(&mut packet[8..], 1);
        assert!(chan.process(&mut NetMessage::new(packet)));
        assert!(chan.reliable_buf.is_empty());
    }

    /// A header longer than a fragment leaves no room for the first bytes of the file. The original
    /// engine then copies a negative size.
    #[test]
    fn a_file_name_longer_than_a_fragment_is_refused() {
        let name = format!("!{}", "n".repeat(255));
        let mut small = chan(256);
        assert!(!small.create_file_fragments_from_buffer(&name, &[3; 5000]));
        assert!(chan(1024).create_file_fragments_from_buffer(&name, &[3; 5000]));
    }

    /// The fragments of a message that never completes stay within the longest message.
    #[test]
    fn received_fragments_are_bounded() {
        for (stream, max) in MAX_FRAGMENTS.into_iter().enumerate() {
            let mut chan = chan(1024);
            for count in 1..=max as u32 {
                for id in [1, count / 2 + 1, count] {
                    chan.keep_fragment(stream, make_fragid(id, count), &[1; FRAGMENT_MAX_SIZE]);
                }
            }
            assert_eq!(chan.incomingbufs[stream].len(), max + 1);
        }
    }

    #[test]
    fn a_string_ends_at_a_nul_and_at_the_end() {
        let mut msg = NetMessage::new(b"ab\0cd\xffef".to_vec());
        assert_eq!(msg.read_string(), b"ab");
        assert_eq!(msg.read_string(), b"cd\xffef");
        assert!(msg.badread);
    }

    /// Failed fixed-width reads do not advance the cursor, while the bounded string reader consumes
    /// the first byte left behind its output.
    #[test]
    fn message_readers_keep_reference_sentinels_and_cursors() {
        let mut msg = NetMessage::new(
            [
                0xff, 0x7f, // short
                0x78, 0x56, 0x34, 0x12, // long
                b'c', 0,
            ]
            .to_vec(),
        );
        assert_eq!(msg.read_short(), Some(0x7fff));
        assert_eq!(msg.read_long(), Some(0x1234_5678));
        assert_eq!(msg.read_string(), b"c");
        assert_eq!(msg.read_short(), None);
        assert_eq!(msg.readcount, 8);
        assert!(msg.badread);

        let mut exact = vec![b'x'; 8191];
        exact.push(0);
        let mut msg = NetMessage::new(exact);
        assert_eq!(msg.read_string(), vec![b'x'; 8191]);
        assert_eq!(msg.readcount, 8192);
        assert!(!msg.badread);

        let mut long = vec![b'x'; 8192];
        long.push(b'z');
        long.push(0);
        let mut msg = NetMessage::new(long);
        assert_eq!(msg.read_string(), vec![b'x'; 8191]);
        assert_eq!(msg.read_byte(), Some(b'z'));
        assert!(!msg.badread);

        let mut cut = NetMessage::new(vec![b'x'; 8192]);
        let line = cut.read_string_with_status();
        assert_eq!(line.bytes, vec![b'x'; 8191]);
        assert!(!line.badread, "a length cut is not a cut packet");
    }

    /// The last seven are cases of our own.
    // Test: SecurityChecks.IsSafeFileExtension
    #[test]
    fn safe_names() {
        for (name, safe) in [
            ("radio/go.wav", true),
            ("radio/go.WAV", true),
            ("textures.wad", true),
            ("!QWERTY", true),
            ("../file.txt", false),
            ("/home/file.txt", false),
            ("C:/Windows/file.txt", false),
            ("models\\terror.mdl", false),
            ("file~.mdl", false),
            ("file.wav.", false),
            ("file.dll.txt", false),
            ("halflife.wad", false),
            ("pak0.pak", false),
            ("xeno.wad", false),
            ("file.cfg", false),
            ("file.lst", false),
            ("file.exe", false),
            ("file.vbs", false),
            ("file.com", false),
            ("file.bat", false),
            ("file.dll", false),
            ("file.ini", false),
            ("file.log", false),
            ("file.so", false),
            ("file.dylib", false),
            ("file.sys", false),
            ("file.SYS", false),
            ("maps/de_dust.bsp", true),
            ("/etc/passwd", false),
            ("..\\x.bsp", false),
            ("a.DLL", false),
            ("a.so", false),
            ("a.sox", true),
            ("a.b.wav", false),
            ("a..wav", false),
            ("noext", false),
        ] {
            assert_eq!(is_safe_file_to_download(name), safe, "{name}");
        }
        // The engine looks at a copy of 259 letters, which cuts the extension of a longer name.
        for (letters, safe) in [(255, true), (256, false), (257, false)] {
            let name = "a".repeat(letters) + ".wav";
            assert_eq!(is_safe_file_to_download(&name), safe, "{letters} letters");
        }
    }

    // Test: Download.FileTransferActiveDetection
    #[test]
    fn a_file_that_waits_or_is_being_sent_is_found() {
        let mut chan = chan(1024);
        assert!(!chan.is_file_transfer_active("models/model.mdl"));
        chan.waitlist[FRAG_FILE_STREAM].push_back(Waiting::File("models/model.mdl".into()));
        assert!(chan.is_file_transfer_active("models/model.mdl"));
        assert!(chan.is_file_transfer_active("MODELS/MODEL.MDL"));
        assert!(!chan.is_file_transfer_active("models/other.mdl"));
        chan.waitlist[FRAG_FILE_STREAM].clear();
        let sound = Batch::new(
            "sound/ambient.wav",
            Vec::new(),
            Body::Bytes(vec![1]),
            1,
            1024,
        );
        chan.fragbufs[FRAG_FILE_STREAM] = sound;
        assert!(chan.is_file_transfer_active("sound/ambient.wav"));
    }

    /// A buffer keeps its place, and is sent when its bytes are there.
    #[test]
    fn a_buffer_waits_for_its_bytes() {
        let mut chan = chan(32);
        let bytes = vec![7; 40];
        let one = Packed::new(&bytes, false);
        for name in ["!one", "!gone", "!two"] {
            chan.queue_buffer(name);
        }
        chan.set_blocksize(1024);
        assert_eq!(chan.buffers_waiting(), 3);
        assert!(chan.is_file_transfer_active("!TWO"));
        assert!(sent(&mut chan)[FRAG_FILE_STREAM].is_none());
        assert_eq!(chan.wanted_buffer(), Some("!one"));
        chan.supply(Some(&one));
        assert_eq!(chan.wanted_buffer(), None);
        chan.supply(None);
        assert_eq!(chan.buffers_waiting(), 2);
        // The pieces have the size of the time of the request.
        let mut file = Vec::new();
        for id in 1..=2 {
            let (at, count, piece) = sent(&mut chan)[FRAG_FILE_STREAM].take().expect("a piece");
            assert_eq!((at, count), (id, 2));
            file.extend(piece);
            ack(&mut chan);
        }
        assert_eq!(file[..22], *b"!one\0uncompressed\0\x28\0\0\0");
        assert_eq!(file[22..], bytes);
        assert_eq!(chan.wanted_buffer(), Some("!gone"));
        chan.supply(None);
        assert_eq!(chan.wanted_buffer(), Some("!two"));
        chan.supply(Some(&one));
        assert!(sent(&mut chan)[FRAG_FILE_STREAM].is_some());
    }

    /// The bytes that pile up while the client acks a fragment do not drop it. They go out as
    /// fragments once there are more than one packet takes.
    #[test]
    fn a_long_message_waits_and_leaves_as_fragments() {
        for (len, waits) in [(MAX_MSGLEN, 0), (MAX_MSGLEN + 1, 1)] {
            let mut chan = chan(1024);
            chan.write(&vec![3; len]);
            assert!(!chan.overflowed());
            let [fragment, _] = sent(&mut chan);
            assert_eq!(chan.message_len(), 0);
            assert_eq!(fragment.map_or(0, |(_, count, _)| count), waits);
        }
    }

    #[test]
    fn reliable_write_stops_at_the_payload_limit() {
        let mut chan = chan(1024);
        chan.write(&vec![3; NET_MAX_PAYLOAD]);
        assert_eq!(chan.message_len(), NET_MAX_PAYLOAD);
        assert!(!chan.overflowed(), "a full buffer is not too full");
        chan.write(&[4]);
        assert!(chan.overflowed());
        assert_eq!(chan.message_len(), 1);
        chan.write(&[5, 6]);
        assert!(chan.overflowed());
        assert_eq!(chan.message_len(), 3);
    }

    /// A packet holds 4010 bytes. A datagram that does not fit beside the reliable part is left
    /// out, and the reliable part goes alone.
    #[test]
    fn a_datagram_past_the_send_buffer_is_left_out() {
        for (reliable, fits) in [(2, true), (3, false)] {
            let mut chan = chan(1024);
            chan.write(&vec![3; reliable]);
            let packet = chan.transmit(&[9; 4000]).expect("packet");
            let want = if fits { 4010 } else { 16 };
            assert_eq!(packet.len(), want, "{reliable} reliable bytes");
        }
    }

    #[test]
    fn the_oldest_bad_size_makes_room_and_too_many_in_one_second_are_refused() {
        let refused_at = |max, min, times: &[f64]| {
            let mut chan = chan(1024);
            chan.env.decompression_max_ratio = 50.0;
            chan.env.decompression_max_failures = max;
            chan.env.decompression_min_failures = min;
            chan.env.decompression_min_failuretime = 1.0;
            chan.env.decompression_punish = -1.0;
            // One byte that becomes two is exactly 50 percent, which counts.
            let refused = times.iter().position(|&time| {
                chan.env.realtime = time;
                !chan.validate_decompress(0, 1, 2)
            });
            assert!(chan.validate_decompress(1, 1, 2), "each stream has its own");
            refused
        };
        assert_eq!(refused_at(3.0, 2.0, &[1.0, 3.0, 5.0, 6.0]), Some(3));
        // The newest of the old times stays after the second shift.
        assert_eq!(refused_at(3.0, 2.0, &[1.0, 3.0, 5.0, 7.0, 8.0]), Some(4));
        // One old time is dropped, so the last one before is not counted twice.
        assert_eq!(refused_at(3.0, 3.0, &[0.25, 2.25, 4.25, 4.75]), None);
    }

    // Where the limit is the only bound
    #[test]
    fn a_file_that_does_not_shrink_still_has_room_for_its_stream() {
        let mut state = 1_u32;
        let noise: Vec<u8> = std::iter::repeat_with(|| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .take(200_000)
        .collect();
        let mut out = Vec::new();
        assert!(bz2_compress(&noise, usize::MAX, &mut out));
        assert!(out.len() > noise.len());
        assert_eq!(bz2_decompress(&out, noise.len()), Some(noise));
    }

    #[test]
    fn normal_fragments_use_bz2_when_it_fits() {
        let mut chan = chan(1024);
        chan.create_fragments(&vec![b'x'; 2800]);
        let [fragment, _] = sent(&mut chan);
        assert!(fragment.unwrap().2.starts_with(&BZ2_MAGIC));
    }

    #[test]
    fn short_normal_fragment_compresses_through_wrapped_capacity() {
        let mut chan = chan(1024);
        chan.create_fragments(&[7, 8]);
        let [fragment, _] = sent(&mut chan);
        let want = [BZ2_MAGIC.as_slice(), &stream(&[7, 8], 9)].concat();
        assert_eq!(fragment, Some((1, 1, want)));
    }

    #[test]
    fn bz2_prefixed_normal_fragment_is_not_recompressed() {
        let mut chan = chan(1024);
        let msg = [BZ2_MAGIC.as_slice(), &[b'x'; 2800]].concat();
        chan.create_fragments(&msg);
        for (i, piece) in msg.chunks(1024).enumerate() {
            let [fragment, _] = sent(&mut chan);
            assert_eq!(fragment, Some((i as u32 + 1, 3, piece.to_vec())));
            ack(&mut chan);
        }
    }

    #[test]
    fn disk_file_stays_uncompressed_when_bz2_does_not_shrink_it() {
        let root = scratch("grow");
        fs::write(root.join("x.txt"), b"ab").unwrap();
        let mut chan = Netchan::new(root.clone(), 1024);
        chan.env.sv_filetransfercompression = 1.0;
        assert!(chan.create_file_fragments("x.txt"));
        let [_, fragment] = sent(&mut chan);
        assert_eq!(fragment.unwrap().2, b"x.txt\0uncompressed\0\x02\0\0\0ab");
        assert!(!root.join("x.txt.ztmp").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn buffer_file_fragments_advertise_bz2() {
        let mut chan = chan(1024);
        assert!(chan.create_file_fragments_from_buffer("x.txt", &vec![b'x'; 2800]));
        let [_, fragment] = sent(&mut chan);
        assert!(fragment.unwrap().2.starts_with(b"x.txt\0bz2\0"));
    }

    /// `sv_filetransfermaxsize` holds for the request and again when the file is opened.
    #[test]
    fn disk_file_transfer_obeys_live_maximum() {
        let root = scratch("max");
        fs::write(root.join("x.txt"), b"12345678901").unwrap();
        let mut chan = Netchan::new(root.clone(), 1024);
        chan.env.sv_filetransfermaxsize = 10.0;
        assert!(!chan.create_file_fragments("x.txt"));
        chan.env.sv_filetransfermaxsize = 11.0;
        assert!(chan.create_file_fragments("x.txt"));
        chan.env.sv_filetransfermaxsize = 10.0;
        assert_eq!(sent(&mut chan), [None, None]);
        let line = "Warning:  File x.txt is too big to transfer from host 0.0.0.0:0";
        assert_eq!(chan.log, [Line::Con(line.into())]);
        fs::remove_dir_all(root).unwrap();
    }

    /// The compressed copy is made when the turn of the file comes, and the next client gets it
    /// also without `sv_filetransfercompression`.
    #[test]
    fn disk_file_transfer_creates_and_reuses_bz2_cache() {
        let root = scratch("bz2");
        fs::write(root.join("x.txt"), vec![b'x'; 2800]).unwrap();
        let mut made = Netchan::new(root.clone(), 1024);
        made.env.sv_filetransfercompression = 1.0;
        assert!(made.create_file_fragments("x.txt"));
        assert!(!root.join("x.txt.ztmp").exists());
        let [_, made] = sent(&mut made);
        assert!(root.join("x.txt.ztmp").is_file());
        assert!(made.as_ref().unwrap().2.starts_with(b"x.txt\0bz2\0"));

        let mut reused = Netchan::new(root.clone(), 1024);
        assert!(reused.create_file_fragments("x.txt"));
        assert_eq!(sent(&mut reused)[1], made);
        fs::remove_dir_all(root).unwrap();
    }
}
