//! The readers of files. A file reaches the server from a map archive, from an admin, or from a
//! client that uploads its logo.

use gs_engine::cmd::{Console, Env};
use gs_engine::custom::{create_customization, FROM_HPAK, IGNORE_INIT, VALIDATED};
use gs_engine::hashpak::{self as hpk, PakResource};
use gs_engine::{decals, frames};
use gs_hooks::surface::TraceResult;
use gs_nav::{LadderBox, NavErrorType, NavMesh, NavPlayer, NavWorld, NoPhrases, Obstacle};
use gs_nav::{PlaceNames, Vec3};
use gs_proto::bits::{BitReader, BitWriter, SizeBuf, PAD};
use gs_proto::delta::{self as deltas, layout, lst, Delta, DESC_IMAGE};
use gs_proto::delta::{DT_BYTE, DT_INTEGER, DT_SHORT, DT_STRING};
use gs_studio::{Drawn, LastSequence, Model, Pose, Stance};

use super::{cvars, take, Folder, DELTA_LST};

/// A model: its bounds, its body variations, and poses of its first sequences. The last bytes of
/// the file are also the pose. It got there when a pose gave a hitbox.
pub fn mdl(data: &[u8]) -> bool {
    assert!(frames::frame_count(data) >= 1);
    let _ = Model::file_bounds(data);
    let Ok(model) = Model::parse_with_groups(data, |_| Some(data.to_vec())) else {
        return false;
    };
    let mut posed = false;
    let mut tail = &data[data.len().saturating_sub(32)..];
    let float = |tail: &mut &[u8]| f32::from_le_bytes(take(tail));
    let mut stance = Stance::default();
    let (mut bones, mut hulls, mut again) = (Vec::new(), Vec::new(), Vec::new());
    for sequence in (-1..9).chain([i32::MAX]) {
        let frame = float(&mut tail);
        // Every other pose is as a client draws it, and reuses the frame.
        let drawn = (sequence % 2 != 0).then_some(Drawn {
            gaitframe: frame,
            last: Some(LastSequence {
                sequence: sequence.saturating_sub(1),
                frame,
                weight: frame,
            }),
        });
        let pose = Pose {
            frame,
            sequence,
            angles: std::array::from_fn(|_| float(&mut tail)),
            origin: [8.0, -8.0, 0.5],
            controller: take(&mut tail),
            blending: take(&mut tail),
            yaw: float(&mut tail),
            pitch: float(&mut tail),
            gaitsequence: 8 - sequence.min(8),
            gaityaw: None,
            drawn,
        };
        if model.bone_transforms_into(&pose, &mut bones).is_ok() {
            assert_eq!(bones.len(), model.num_bones());
        }
        for skip_shield in [false, true] {
            let size = [4.0, 0.0, f32::MAX];
            let first = model.hitboxes_into(&pose, size, skip_shield, &mut stance, &mut hulls);
            assert!(hulls.len() <= model.num_hitboxes());
            posed |= !hulls.is_empty();
            // The kept bones give what new ones give.
            let mut new = Stance::default();
            let second = model.hitboxes_into(&pose, size, skip_shield, &mut new, &mut again);
            assert_eq!(first, second);
            assert_eq!(format!("{hulls:?}"), format!("{again:?}"));
            for hull in &hulls {
                hull.trace([0.0; 3], pose.angles);
            }
        }
    }
    posed
}

/// A sprite: only its header is read.
pub fn spr(data: &[u8]) -> bool {
    let count = frames::frame_count(data);
    assert!(count >= 1);
    let sprite = frames::sprite_frames(data);
    if let Some(frames) = sprite {
        assert_eq!(count, frames.max(1));
    }
    assert_eq!(frames::model_frames(&[1, count], 1), count);
    sprite.is_some()
}

/// A decal file. Two of them become one list. It got there when the file has a lump.
pub fn wad(data: &[u8]) -> bool {
    let Ok(lumps) = decals::read_wad3(data) else {
        return false;
    };
    assert!(lumps.len() <= data.len() / 32, "more lumps than the file");
    for lump in &lumps {
        assert!(lump.name.chars().count() <= 16);
        assert!(!lump.name.contains('\0'));
    }
    let count = lumps.len();
    let list = decals::merge_wads(vec![lumps.clone(), lumps]);
    assert!(list.len() <= 2 * count);
    count > 0
}

/// A navigation mesh on a map without walls.
struct Field<'a>(&'a [u8]);

impl NavWorld for Field<'_> {
    fn trace_line(&mut self, _: Vec3, end: Vec3, _: i32, _: Option<u16>) -> TraceResult {
        TraceResult {
            fraction: 1.0,
            end_pos: end,
            ..TraceResult::default()
        }
    }
    fn obstacle(&mut self, _: u16) -> Obstacle {
        Obstacle::Other
    }
    fn ladders(&mut self) -> Vec<LadderBox> {
        Vec::new()
    }
    fn random_long(&mut self, low: i32, _: i32) -> i32 {
        low
    }
    fn map_name(&mut self) -> String {
        "map".into()
    }
    fn load_file(&mut self, _: &str) -> Option<Vec<u8>> {
        Some(self.0.to_vec())
    }
    fn file_size(&mut self, _: &str) -> i32 {
        1000
    }
    fn console_echo(&mut self, text: &str) {
        assert!(text.len() < 1024);
    }
    fn alert_console(&mut self, _: &str) {}
    fn hint_to_all(&mut self, _: &str) {}
    fn bot_debug(&mut self) -> bool {
        true
    }
    fn phrases(&self) -> &dyn PlaceNames {
        &NoPhrases
    }
    fn closest_player(&mut self, _: Vec3, _: Option<i32>) -> Option<(u16, f32)> {
        None
    }
    fn closest_hostage(&mut self, _: Vec3) -> Option<(u16, f64)> {
        None
    }
    fn max_clients(&mut self) -> u16 {
        0
    }
    fn player(&mut self, _: u16) -> Option<NavPlayer> {
        None
    }
    fn beam(&mut self, _: Vec3, _: Vec3, _: i32, _: [u8; 3]) {}
}

/// A navigation mesh. What is saved loads again, and saves the same. It got there when the mesh
/// loads.
pub fn nav(data: &[u8]) -> bool {
    gs_nav::sanity_check(&mut Field(data), Some("map"));
    let mut mesh = NavMesh::default();
    if mesh.load(&mut Field(data)) != NavErrorType::Ok {
        return false;
    }
    let saved = mesh.save(&mut Field(&[]));
    // An approach or an encounter is as long in the file as in the saved one.
    assert!(saved.len() <= data.len() + 64, "more than the file had");
    let mut mesh = NavMesh::default();
    assert_eq!(mesh.load(&mut Field(&saved)), NavErrorType::Ok);
    let again = mesh.save(&mut Field(&[]));
    assert_eq!(saved.len(), again.len());
    // SpotEncounter keeps `t` as a byte, cut and not rounded, so it can be one less each time.
    let near = |(a, b): (&u8, &u8)| *a == *b || *a == b.wrapping_add(1);
    assert!(saved.iter().zip(&again).all(near), "not the same mesh");
    true
}

/// custom.hpk, first as it is, then after the check that each map change does. It got there when
/// the file gives a logo.
pub fn hashpak(data: &[u8]) -> bool {
    const PAK: &str = "custom.hpk";
    let (folder, mut cvars) = (Folder::new(), cvars());
    let fs = folder.fs();
    let path = folder.game().join(PAK);
    let file = |name: &str| std::fs::read(folder.game().join(name)).unwrap_or_default();
    std::fs::write(&path, data).expect("the file");

    let mut gave = false;
    for index in 0..4 {
        let Some(found) = hpk::resource_for_index(&mut cvars, &fs, PAK, index) else {
            continue;
        };
        let same = hpk::resource_for_hash(&mut cvars, &fs, PAK, &found.md5);
        assert_eq!(same.map(|r| r.md5), Some(found.md5));
        let lump = hpk::data(&mut cvars, &fs, PAK, &found.md5).unwrap_or_default();
        assert!(lump.len() <= data.len(), "more than the file has");
        gave |= !lump.is_empty();
    }
    let mut console = Console::new();
    for line in ["hpklist custom", "hpkval custom", "hpkextract custom all"] {
        let mut out = String::new();
        let mut env = Env {
            cvars: &mut cvars,
            files: Some(&fs),
            out: &mut out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.execute_string(&mut env, line.as_bytes());
    }
    assert_eq!(file(PAK), data, "a command that reads wrote to the file");

    let lump = [7u8; 1024];
    let resource = PakResource {
        name: std::array::from_fn(|i| *b"!MD5".get(i).unwrap_or(&0)),
        kind: 3,
        index: 0,
        download_size: lump.len() as i32,
        flags: 4,
        md5: gs_proto::md5::md5(&lump),
        playernum: 1,
        reserved: [0; 32],
    };
    // hpkremove fills the lumps of a damaged file up, as the original does, but only so far
    // (GROW_MAX and PAD_MAX in hashpak.rs). Each of the two writes the directory, of at most
    // 0x8000 entries of 144 bytes, also when the file has only a part of it.
    hpk::add_lump(&mut cvars, &fs, false, PAK, &resource, &lump);
    let longest = 2 * data.len() + (17 << 20) + 2 * 0x8000 * 144;
    assert!(file(PAK).len() <= longest, "the file grew too much");
    hpk::remove_lump(&mut cvars, &fs, PAK, &resource);
    assert!(file(PAK).len() <= longest, "the file grew too much");

    std::fs::write(&path, data).expect("the file");
    hpk::check_integrity(&mut cvars, &fs, PAK);
    hpk::check_size(&mut cvars, &fs, PAK);
    let whole = path.exists();
    hpk::add_lump(&mut cvars, &fs, true, PAK, &resource, &lump);
    hpk::flush(&mut cvars, &fs);
    if !whole {
        let kept = hpk::data(&mut cvars, &fs, PAK, &resource.md5);
        assert_eq!(kept.as_deref(), Some(&lump[..]));
        hpk::remove_lump(&mut cvars, &fs, PAK, &resource);
        assert!(!path.exists(), "the last lump takes the file with it");
    }
    folder.check();
    gave
}

/// The logo of a client. Four bytes say which size the client told, with one byte of flags.
/// It got there when the client has the logo.
pub fn decal(mut data: &[u8]) -> bool {
    let [kind] = take(&mut data);
    let told = i32::from_le_bytes(take(&mut data));
    let size = if kind & 1 == 0 {
        data.len() as i32
    } else {
        told
    };
    let (folder, mut cvars) = (Folder::new(), cvars());
    std::fs::write(folder.game().join("logo.wad"), data).expect("the file");
    let resource = PakResource {
        name: std::array::from_fn(|i| *b"logo.wad".get(i).unwrap_or(&0)),
        kind: 3,
        index: 0,
        download_size: size,
        flags: 4,
        md5: gs_proto::md5::md5(data),
        playernum: 0,
        reserved: [0; 32],
    };
    let flags = [0, VALIDATED, IGNORE_INIT, FROM_HPAK][usize::from(kind >> 1 & 3)];
    let mut list = Vec::new();
    let fs = folder.fs();
    let added = create_customization(&mut cvars, &fs, &mut list, &resource, 5, flags);
    assert_eq!(list.len(), usize::from(added), "refused, but in the list");
    if let Some(custom) = list.first() {
        assert_eq!(custom.buffer.as_deref(), Some(data));
        assert_eq!(custom.resource.playernum, 5);
    }
    folder.check();
    added
}

fn buffer() -> SizeBuf {
    SizeBuf::new(vec![0; 65_536 + PAD], 65_536, 0, 0)
}

/// Writes `to` against `from`, and reads it.
fn written_and_read(from: &[u8], to: &[u8], table: &Delta) -> Vec<u8> {
    let mut sb = buffer();
    let mut w = BitWriter::start(&mut sb);
    deltas::write_delta(from, to, true, table, 10.0, &mut w);
    w.end();
    assert!(!sb.overflowed());
    let mut read = from.to_vec();
    let mut r = BitReader::start(&sb, 0);
    deltas::parse_delta(from, &mut read, table, 10.0, &mut r).expect("our own delta");
    assert!(!r.bad_read(), "the delta is shorter than what it says");
    read
}

/// `delta.lst`, and the svc_deltadescription that a client gets from it. It got there when
/// a table has a field.
pub fn delta_lst(data: &[u8]) -> bool {
    let mut fields = 0;
    let text = String::from_utf8_lossy(data);
    let meta = deltas::meta_delta();
    for layout in layout::TABLES {
        let Ok(table) = lst::load(&text, layout.name) else {
            continue;
        };
        fields += table.fields().len();
        let mut sb = buffer();
        deltas::write_svc_deltadescription(&mut sb, &[&table]);
        assert!(!sb.overflowed());
        let mut r = BitReader::start(&sb, 1 + layout.name.len() + 1);
        assert_eq!(r.read_bits(16) as usize, table.fields().len());
        for field in table.fields() {
            let mut image = [0; DESC_IMAGE];
            deltas::parse_delta(&[0; DESC_IMAGE], &mut image, &meta, 0.0, &mut r).expect("a field");
            let want = deltas::description_image(field);
            assert_eq!(image[..42], want[..42], "type, name, offset and size");
            // Eight bits go out, at most 255 (MSG_WriteBits).
            let bits = (field.significant_bits as u32).min(255);
            assert_eq!(image[44..48], bits.to_le_bytes(), "significant bits");
        }
        assert!(!r.bad_read());
        // The server sends with the table too.
        let from = vec![0; layout.extent];
        let mut to = vec![1; layout.extent];
        *to.last_mut().expect("a struct has bytes") = 0;
        written_and_read(&from, &to, &table);
        // A string that has no end in its struct.
        let mut w = BitWriter::start(&mut sb);
        deltas::write_delta(&from, &vec![1; layout.extent], false, &table, 10.0, &mut w);
        w.end();
        assert!(!sb.overflowed());
    }
    fields > 0
}

/// A delta from the network, for the table that the first byte names. It got there when the
/// delta is whole and changes a field.
pub fn delta(mut data: &[u8]) -> bool {
    let [table] = take(&mut data);
    let layout = layout::TABLES[usize::from(table) % layout::TABLES.len()];
    let table = lst::load(DELTA_LST, layout.name).expect("the committed delta.lst");
    let mut image = data.to_vec();
    image.resize(data.len() + PAD, 0);
    let sb = SizeBuf::new(image, data.len(), data.len(), 0);
    let from = vec![0; layout.extent];
    let mut to = from.clone();
    let mut r = BitReader::start(&sb, 0);
    let Ok(bits) = deltas::parse_delta(&from, &mut to, &table, 10.0, &mut r) else {
        return false;
    };
    if r.bad_read() {
        return false;
    }
    assert!(bits as usize <= 8 * data.len());
    assert!(r.end().readcount <= data.len());
    let again = written_and_read(&from, &to, &table);
    for f in table.fields() {
        let whole = matches!(f.base(), DT_BYTE | DT_SHORT | DT_INTEGER);
        // A field with a factor loses its last bits, as in the original.
        let at = if f.base() == DT_STRING {
            f.offset..to.len()
        } else if whole && f.premultiply == 1.0 && f.postmultiply == 1.0 {
            f.offset..f.offset + f.width()
        } else {
            continue;
        };
        let text = |image: &[u8]| -> Vec<u8> {
            let bytes = &image[at.clone()];
            let end = bytes.iter().position(|&b| b == 0 && f.base() == DT_STRING);
            bytes[..end.unwrap_or(bytes.len())].to_vec()
        };
        assert_eq!(text(&to), text(&again), "{}", f.name);
    }
    from != to
}
