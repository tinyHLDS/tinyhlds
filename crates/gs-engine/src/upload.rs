//! The upload of a logo: the client announces it, is asked for it when custom.hpk does not have
//! it, and sends it. Every list, size and byte here comes from a player.

use gs_proto::text::Text as _;
use std::collections::VecDeque;

use gs_hooks::surface::CvarRef;
use gs_proto::netchan::{NetMessage, Packed};

use crate::custom::{
    create_customization, sizeof_resource_list, validate_decal, Customization, FROM_HPAK,
    IGNORE_INIT, RES_CUSTOM, T_DECAL, VALIDATED,
};
use crate::cvars::Cvars;
use crate::fs::GameFs;
use crate::hashpak::{add_lump, data, has_room, hex, resource_for_hash, PakResource};
use crate::resources::RES_WASMISSING;

const PAK: &str = "custom.hpk";
const SVC_CUSTOMIZATION: u8 = 46;
/// FRAGMENT_MAX_SIZE.
const FRAGMENT_MAX: u32 = 1024;
/// How many logos the server takes from a client until the next map. The original has no limit,
/// and a player has one logo.
const CUSTOM_MAX: usize = 8;

/// What a client has announced and uploaded (client_t). The original has lists of resources, but
/// no client gets more than one into them.
#[derive(Default)]
pub(crate) struct Uploads {
    /// `uploading`: a list came, and it is not registered yet.
    uploading: bool,
    /// `resourcesneeded`: the logo that the server waits for.
    needed: Option<PakResource>,
    /// `resourcesonhand`: the logo that the server has.
    on_hand: Option<PakResource>,
    /// `customdata`, the newest first.
    custom: Vec<Customization>,
    /// The files that came for the lists on this map.
    taken: usize,
}

impl Uploads {
    fn clear_lists(&mut self) {
        self.needed = None;
        self.on_hand = None;
    }

    /// Forgets all but `uploading`, as SV_InactivateClients and SV_ClearClientStates do at a
    /// level change.
    pub fn level_changed(&mut self) {
        *self = Self {
            uploading: self.uploading,
            ..Self::default()
        };
    }

    fn move_to_on_hand(&mut self) {
        self.on_hand = self.needed.take();
    }

    /// Reads the list of the client's own files, which is its logo or nothing. The answer is a
    /// command for the client, or the reason to drop it. `registered` is `uploaddoneregistering`.
    pub fn parse_resource_list(
        &mut self,
        cvars: &mut Cvars,
        fs: &GameFs,
        registered: &mut bool,
        msg: &mut NetMessage,
    ) -> Result<Option<String>, &'static str> {
        let total = msg.read_short().unwrap_or(-1);
        self.clear_lists();
        if total > 1 {
            return Err("Too many resources in client resource list");
        }
        if total == 1 {
            let Some(resource) = read_resource(msg) else {
                return Ok(None);
            };
            self.needed = Some(resource);
        }
        if !allowed(cvars) {
            return Ok(None);
        }
        cvars.con_dprintf("Verifying and uploading resources...\n");
        let (size, _) = sizeof_resource_list(&self.needed);
        if size > 0 {
            let kib = |n: i32| f64::from(n) / 1024.0;
            // The original prints the number of resources here, not their size.
            let total = kib(total.into());
            cvars.con_dprintf(&format!("Custom resources total {total:.2}K\n"));
            cvars.con_dprintf(&format!("  Decals:  {:.2}K\n", kib(size)));
            cvars.con_dprintf("----------------------\n");
            let missing = self.estimate_needed(cvars, fs);
            let max = f64::from(cvars.float(CvarRef::Name("sv_uploadmax"))) * 1024.0 * 1024.0;
            if f64::from(missing) > max {
                self.clear_lists();
                return Ok(None);
            }
            cvars.con_dprintf(&if missing > 1024 {
                format!("Resources to request: {:.2}K\n", kib(missing))
            } else {
                format!("Resources to request: {missing} bytes\n")
            });
        }
        self.uploading = true;
        *registered = false;
        Ok(self.batch_upload_request(cvars, fs))
    }

    /// The bytes that the server does not have.
    fn estimate_needed(&mut self, cvars: &mut Cvars, fs: &GameFs) -> i32 {
        match &mut self.needed {
            Some(logo) if resource_for_hash(cvars, fs, PAK, &logo.md5).is_none() => {
                logo.flags |= RES_WASMISSING;
                logo.download_size
            }
            _ => 0,
        }
    }

    /// Asks for the logo that is missing.
    fn batch_upload_request(&mut self, cvars: &mut Cvars, fs: &GameFs) -> Option<String> {
        let logo = self.needed.as_ref()?;
        if logo.flags & RES_WASMISSING != 0 {
            let (md5, size) = (logo.md5, logo.download_size as usize);
            if !check_file(cvars, fs, &md5) && self.taken < CUSTOM_MAX && has_room(cvars, size) {
                let now = cvars.float(CvarRef::Name("sv_delayed_spray_upload")) == 0.0;
                return now.then(|| format!("upload \"!MD5{}\"\n", hex(&md5)));
            }
        }
        self.move_to_on_hand();
        None
    }

    /// What `sendents` asks for, when the request has waited for the larger fragments that a
    /// client in the game sends.
    pub fn delayed_request(&self, cvars: &Cvars) -> Vec<String> {
        let set = |name| cvars.float(CvarRef::Name(name)) != 0.0;
        let missing = |logo: &&PakResource| logo.flags & RES_WASMISSING != 0;
        let logo = self.needed.as_ref().filter(missing);
        let Some(logo) = logo.filter(|_| set("sv_delayed_spray_upload")) else {
            return Vec::new();
        };
        let mut commands = Vec::new();
        if set("sv_tinyhlds_force_dlmax") {
            commands.push(format!("cl_dlmax {FRAGMENT_MAX}\n"));
        }
        commands.push(format!("upload !MD5{}\n", hex(&logo.md5)));
        commands
    }

    /// Whether a list came whose logo is on hand, so that SV_UploadComplete registers it.
    pub fn complete(&self, registered: bool) -> bool {
        self.uploading && !registered && self.needed.is_none()
    }

    pub fn brings_logo(&self) -> bool {
        self.on_hand.is_some()
    }

    /// `customdata`: the logo in use, and in front of it one that came for a list that is not
    /// registered yet. A player has no more; only who uploads one logo after the other has.
    pub fn logos(&self) -> &[Customization] {
        &self.custom[..self.custom.len().min(2)]
    }

    /// A client that connects again in his slot keeps the list: SV_ConnectClient does not clear
    /// `customdata`. He brings no more files to a map by it.
    pub fn kept(self) -> Self {
        Self {
            custom: self.custom,
            taken: self.taken,
            ..Self::default()
        }
    }

    /// Makes the list of logos again from the one on hand, which is read and checked. Returns
    /// it, or None when there is none to use. `client` is the name of the player.
    ///
    /// The loop of the original looks for a second resource with the same hash. No client has
    /// two resources.
    pub fn create_list(
        &mut self,
        cvars: &mut Cvars,
        fs: &GameFs,
        client: &str,
    ) -> Option<&Customization> {
        self.uploading = false;
        self.custom.clear();
        let logo = self.on_hand.as_ref()?;
        if !create_customization(cvars, fs, &mut self.custom, logo, 255, FROM_HPAK) {
            let invalid = if allowed(cvars) { "invalid " } else { "" };
            let line = format!("Ignoring {invalid}custom decal from {client}\n");
            cvars.con_dprintf(&line);
        }
        self.custom.first()
    }

    /// Takes the file that came, when it is the logo that the server waits for.
    pub fn process_file(
        &mut self,
        cvars: &mut Cvars,
        fs: &GameFs,
        name: &str,
        file: &[u8],
        address: std::net::SocketAddrV4,
        client: &str,
    ) {
        if !name.starts_with('!') {
            let line = format!("Ignoring non-customization file upload of {name}\n");
            cvars.con_dprintf(&line);
            return;
        }
        if !allowed(cvars) {
            let what = "customization file upload of";
            cvars.con_dprintf(&format!("Ignoring incoming {what} {name} from {address}\n"));
            return;
        }
        let md5 = hex_convert(name.raw().get(4..).unwrap_or_default());
        let Some(logo) = self.needed.as_mut().filter(|logo| logo.md5 == md5) else {
            cvars.con_dprintf("SV_ProcessFile:  Unrequested decal\n");
            return;
        };
        let (got, size) = (file.len(), logo.download_size);
        if usize::try_from(size) != Ok(got) {
            cvars.con_dprintf(&format!(
                "SV_ProcessFile:  Downloaded {got} bytes for purported {size} byte file\n"
            ));
            return;
        }
        if !validate_decal(cvars, file, size) {
            cvars.con_dprintf(&format!("Invalid custom decal from {client}\n"));
            return;
        }
        self.taken += 1;
        // The file keeps RES_WASMISSING. A lump that is refused ends the upload all the same.
        add_lump(cvars, fs, true, PAK, logo, file);
        logo.flags &= !RES_WASMISSING;
        let logo = logo.clone();
        self.move_to_on_hand();
        if self.custom.iter().any(|c| c.resource.md5 == md5) {
            cvars.con_dprintf("Duplicate resource received and ignored.\n");
            return;
        }
        // IGNORE_INIT has the value of RES_CUSTOM, which is what the original puts in the flags.
        let flags = VALIDATED | FROM_HPAK | IGNORE_INIT;
        if !create_customization(cvars, fs, &mut self.custom, &logo, 255, flags) {
            cvars.con_dprintf(&format!("Error parsing custom decal from {client}\n"));
        }
    }
}

/// svc_customization: the logo of the player in `slot`.
pub(crate) fn customization(slot: usize, logo: &PakResource) -> Vec<u8> {
    let mut msg = vec![SVC_CUSTOMIZATION, slot as u8, logo.kind as u8];
    let name = logo.name.split(|&b| b == 0).next().unwrap_or_default();
    msg.extend_from_slice(name);
    msg.push(0);
    msg.extend_from_slice(&(logo.index as i16).to_le_bytes());
    msg.extend_from_slice(&logo.download_size.to_le_bytes());
    msg.push(logo.flags);
    if logo.flags & RES_CUSTOM != 0 {
        msg.extend_from_slice(&logo.md5);
    }
    msg
}

/// The answer to a channel that wants the file of a logo.
pub(crate) enum LogoFile {
    Ready(Packed),
    Missing,
    /// Ask again in the next frame.
    Later,
}

/// The files of logos as they go out. The original reads and compresses the file for each
/// request, which takes milliseconds, and one packet of a client has 88 of them.
#[derive(Default)]
pub(crate) struct LogoFiles {
    /// The last ones, the newest at the end: when a player brings a logo, all the others ask for
    /// the same file.
    packed: VecDeque<([u8; 16], Packed)>,
    /// When the next file may be read.
    next: f64,
}

impl LogoFiles {
    /// One for each player.
    const KEPT: usize = 32;
    /// The largest file that has a picture (COM_CreateCustomization). To compress one takes about
    /// 4 ms, and 128 KB take 20. A larger file is sent as it is: the client takes both.
    const LARGEST: usize = 20480;
    /// How many bytes are read and compressed in a second. A client takes many packets for each
    /// file, so this is more than he can load.
    const RATE: f64 = 512.0 * 1024.0;

    /// The file `!MD5<hash>` that a channel wants.
    pub fn get(&mut self, cvars: &mut Cvars, fs: &GameFs, name: &str, realtime: f64) -> LogoFile {
        let md5 = hex_convert(name.raw().get(4..).unwrap_or_default());
        if let Some((_, packed)) = self.packed.iter().find(|(of, _)| *of == md5) {
            return LogoFile::Ready(packed.clone());
        }
        if realtime < self.next {
            return LogoFile::Later;
        }
        let file = data(cvars, fs, PAK, &md5).unwrap_or_default();
        self.next = realtime + file.len().max(4096) as f64 / Self::RATE;
        if file.is_empty() {
            return LogoFile::Missing;
        }
        let packed = Packed::new(&file, file.len() <= Self::LARGEST);
        if self.packed.len() == Self::KEPT {
            self.packed.pop_front();
        }
        self.packed.push_back((md5, packed.clone()));
        LogoFile::Ready(packed)
    }
}

/// The logo that `!MD5<32 hex digits>` names, if custom.hpk has it and the server sends logos.
///
/// Part of SV_BeginFileDownload_f
pub(crate) fn has_logo(cvars: &mut Cvars, fs: &GameFs, name: &[u8]) -> bool {
    name.len() == 36
        && name[..4].eq_ignore_ascii_case(b"!MD5")
        && cvars.float(CvarRef::Name("sv_send_logos")) != 0.0
        && resource_for_hash(cvars, fs, PAK, &hex_convert(&name[4..])).is_some()
}

pub(crate) fn allowed(cvars: &Cvars) -> bool {
    cvars.float(CvarRef::Name("sv_allowupload")) != 0.0
}

/// The resource of a list, or None when it is not a logo.
fn read_resource(msg: &mut NetMessage) -> Option<PakResource> {
    let mut resource = PakResource::from_bytes(&[0; PakResource::LEN]);
    let tempdecal = {
        let name = msg.read_string();
        let len = name.len().min(resource.name.len() - 1);
        resource.name[..len].copy_from_slice(&name[..len]);
        name == b"tempdecal.wad"
    };
    resource.kind = msg.read_byte()?.into();
    resource.index = msg.read_short()?.into();
    resource.download_size = msg.read_long()? as i32;
    resource.flags = msg.read_byte()? & !RES_WASMISSING;
    if resource.flags & RES_CUSTOM != 0 {
        resource.md5.copy_from_slice(msg.read_buf(16)?);
    }
    let logo = !msg.badread
        && resource.kind == T_DECAL
        && resource.flags & RES_CUSTOM != 0
        && tempdecal
        && (1..=1 << 30).contains(&resource.download_size);
    logo.then_some(resource)
}

/// Whether the server has the logo, or wants none.
fn check_file(cvars: &mut Cvars, fs: &GameFs, md5: &[u8; 16]) -> bool {
    !allowed(cvars) || resource_for_hash(cvars, fs, PAK, md5).is_some()
}

/// The hash that 32 hex digits stand for. It is zero behind the end of the text, where the
/// original leaves what was in its memory.
fn hex_convert(text: &[u8]) -> [u8; 16] {
    let mut md5 = [0; 16];
    for (byte, pair) in md5.iter_mut().zip(text.as_chunks::<2>().0) {
        if pair.contains(&0) {
            break;
        }
        *byte = nibble(pair[0]) << 4 | nibble(pair[1]);
    }
    md5
}

fn nibble(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'A'..=b'F' => c - b'A' + 10,
        b'a'..=b'f' => c - b'a' + 10,
        _ => b'0',
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::tests::logo;
    use crate::hashpak::tests::{announce, Folder};
    use gs_proto::md5::md5;
    use std::net::{Ipv4Addr, SocketAddrV4};

    #[test]
    fn the_hash_in_a_name_is_read_as_the_original_reads_it() {
        let hash = |text: &str| hex_convert(text.as_bytes());
        let all = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
        let twice = [all, all].concat();
        assert_eq!(hash("0123456789abcdef0123456789ABCDEFff"), twice[..]);
        // '0' stands for any other letter, and its high bits come through.
        assert_eq!(hash("x1g21z"), {
            let mut md5 = [0; 16];
            md5[..3].copy_from_slice(&[0x01, 0x02, 0x10 | b'0']);
            md5
        });
        assert_eq!(hash("12\x003456")[..3], [0x12, 0, 0]);
        assert_eq!(hash("123")[..2], [0x12, 0]);
    }

    /// Random lists and files, most of them almost right. A file is stored when it is the logo
    /// that was announced last, and never otherwise, and a client keeps little memory.
    #[test]
    fn only_an_announced_logo_is_stored() {
        let mut f = Folder::new("upload-random");
        let mut seed = 1u32;
        let mut below = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        let mut uploads = Uploads::default();
        let mut registered = false;
        let mut waiting: Option<PakResource> = None;
        let (mut stored, mut asked) = (0, 0);
        for round in 0..20_000 {
            if uploads.taken == CUSTOM_MAX {
                uploads.level_changed();
                waiting = None;
            }
            let mut file = logo(16 * (1 + below(4)), 16 * (1 + below(4)));
            let len = file.len();
            // Many different pictures, some damaged.
            file[60] = below(256) as u8;
            file[61] = below(256) as u8;
            if below(4) == 0 {
                file[below(len as u32) as usize] ^= 1 << below(8);
            }
            let res = announce("tempdecal.wad", &file);
            let pending = waiting.take_if(|_| below(2) == 0);
            if let Some(logo) = pending {
                // Another file under the announced hash, or under its own.
                let named = if below(2) == 0 { logo.md5 } else { res.md5 };
                let known = resource_for_hash(&mut f.cvars, &f.fs, PAK, &res.md5).is_some();
                send(&mut f, &mut uploads, &format!("!MD5{}", hex(&named)), &file);
                let there = resource_for_hash(&mut f.cvars, &f.fs, PAK, &res.md5).is_some();
                assert!(known || !there || md5(&file) == logo.md5, "{round}");
                waiting.clone_from(&uploads.needed);
            } else {
                let mut list = [&[1, 0][..], b"tempdecal.wad\0\x03\0\0"].concat();
                list.extend(res.download_size.to_le_bytes());
                list.push(res.flags);
                list.extend(res.md5);
                let good = below(2) == 0;
                if !good {
                    let at = below(list.len() as u32) as usize;
                    match below(3) {
                        0 => list.truncate(at),
                        1 => list[at] ^= 1 << below(8),
                        _ => list[at] = below(256) as u8,
                    }
                }
                let known = resource_for_hash(&mut f.cvars, &f.fs, PAK, &res.md5).is_some();
                let mut answer = Ok(None);
                f.printed(|c, fs| {
                    let msg = &mut NetMessage::new(list);
                    answer = uploads.parse_resource_list(c, fs, &mut registered, msg);
                });
                waiting.clone_from(&uploads.needed);
                let command = answer.unwrap_or_default();
                assert_eq!(command.is_some(), waiting.is_some(), "{round}");
                if let Some(logo) = &waiting {
                    asked += 1;
                    assert_eq!((logo.kind, logo.file_name()), (3, "tempdecal.wad".into()));
                    assert!((1..=512 * 1024).contains(&logo.download_size));
                    assert_eq!(
                        command,
                        Some(format!("upload \"!MD5{}\"\n", hex(&logo.md5)))
                    );
                }
                if good {
                    assert_eq!(waiting.is_some(), !known, "{round}");
                }
                if waiting.is_some() && good && below(2) == 0 {
                    send(
                        &mut f,
                        &mut uploads,
                        &format!("!MD5{}", hex(&res.md5)),
                        &file,
                    );
                    let there = resource_for_hash(&mut f.cvars, &f.fs, PAK, &res.md5).is_some();
                    let valid = validate_decal(&mut f.cvars, &file, res.download_size);
                    assert_eq!(there, valid, "{round}");
                    assert_eq!(uploads.needed.is_none(), valid, "{round}");
                    stored += usize::from(valid);
                }
            }
            assert!(uploads.custom.len() <= CUSTOM_MAX);
            assert!(uploads.needed.is_none() || uploads.on_hand.is_none());
        }
        assert!(stored > 1000 && asked > 3000, "{stored} of {asked}");
    }

    fn send(f: &mut Folder, uploads: &mut Uploads, name: &str, file: &[u8]) {
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 1);
        f.printed(|c, fs| uploads.process_file(c, fs, name, file, from, "player"));
    }

    /// One file is read for all who want it, and the next one not before its time.
    #[test]
    fn the_files_of_logos_are_read_one_after_the_other() {
        let mut folder = Folder::new("upload-files");
        let (cvars, fs) = (&mut folder.cvars, &folder.fs);
        let mut names = Vec::new();
        for i in 0..40 {
            let mut file = logo(32, 32);
            file[60..100].fill(i);
            let res = announce("tempdecal.wad", &file);
            add_lump(cvars, fs, true, PAK, &res, &file);
            names.push(format!("!MD5{}", hex(&res.md5)));
        }
        let mut files = LogoFiles::default();
        assert!(matches!(
            files.get(cvars, fs, &names[0], 1.0),
            LogoFile::Ready(_)
        ));
        assert!(matches!(
            files.get(cvars, fs, &names[0], 1.0),
            LogoFile::Ready(_)
        ));
        assert!(matches!(
            files.get(cvars, fs, &names[1], 1.001),
            LogoFile::Later
        ));
        assert!(matches!(
            files.get(cvars, fs, &names[1], 1.02),
            LogoFile::Ready(_)
        ));
        let none = format!("!MD5{}", "0".repeat(32));
        assert!(matches!(
            files.get(cvars, fs, &none, 2.0),
            LogoFile::Missing
        ));
        // Also what is not there costs time.
        assert!(matches!(
            files.get(cvars, fs, &none, 2.001),
            LogoFile::Later
        ));
        for (i, name) in names.iter().enumerate() {
            assert!(matches!(
                files.get(cvars, fs, name, 3.0 + i as f64),
                LogoFile::Ready(_)
            ));
        }
        assert_eq!(files.packed.len(), LogoFiles::KEPT);
        for (size, compressed) in [(20480, true), (20481, false)] {
            let file = vec![0; size];
            let res = announce("tempdecal.wad", &file);
            add_lump(cvars, fs, true, PAK, &res, &file);
            let name = format!("!MD5{}", hex(&res.md5));
            let LogoFile::Ready(packed) = files.get(cvars, fs, &name, 99.0 + size as f64) else {
                panic!("{size}");
            };
            assert_eq!(packed.compressed, compressed);
        }
    }
}
