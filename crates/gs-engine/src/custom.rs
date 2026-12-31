//! What a player brings to the server besides the cvars: a logo, the decal that `impulse 201`
//! sprays on a wall. Its file is a WAD3 with one picture, and its bytes come from the player.

use crate::cvars::Cvars;
use crate::fs::GameFs;
use crate::hashpak::{con, data, PakResource};
use gs_hooks::surface::CvarRef;

/// resource_t ucFlags: the resource is of a player.
pub const RES_CUSTOM: u8 = 1 << 2;
/// resourcetype_t.
const T_MODEL: i32 = 2;
pub(crate) const T_DECAL: i32 = 3;
const T_WORLD: usize = 6;
const RT_MAX: usize = 8;

/// FCUST_FROMHPAK: the file is in custom.hpk.
pub const FROM_HPAK: u8 = 1;
/// FCUST_VALIDATED: the logo was checked before.
pub const VALIDATED: u8 = 8;
/// FCUST_IGNOREINIT: do not look for the pictures.
pub const IGNORE_INIT: u8 = 4;

const WAD_HEADER_LEN: u32 = 12;
/// sizeof(lumpinfo_t).
const LUMP_INFO_LEN: i32 = 32;
/// sizeof(miptex_t).
const MIPTEX_LEN: i32 = 40;
/// DECAL_EXTRASIZE: what the engine keeps in front of a picture.
const EXTRA: i32 = 24;

/// customization_t. Its pInfo is the decoded picture, which only a client draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Customization {
    pub resource: PakResource,
    pub translated: bool,
    pub user_data1: i32,
    /// The number of pictures of a logo. The game plays an animation of this many frames.
    pub user_data2: i32,
    /// The file, or None when it was not found.
    pub buffer: Option<Vec<u8>>,
}

/// Adds the resource of a player to the front of his list, unless it is a logo that fails the
/// checks. Returns whether it was added.
///
/// COM_ClearCustomizationList, the other end of it, is `Vec::clear`.
pub fn create_customization(
    cvars: &mut Cvars,
    fs: &GameFs,
    list: &mut Vec<Customization>,
    resource: &PakResource,
    player: u8,
    flags: u8,
) -> bool {
    let size = resource.download_size;
    if size <= 0 {
        return false;
    }
    let buffer = if flags & FROM_HPAK != 0 {
        let Some(lump) = data(cvars, fs, "custom.hpk", &resource.md5) else {
            return false;
        };
        Some(lump)
    } else {
        fs.read(&resource.file_name()).ok()
    };
    let mut custom = Customization {
        resource: resource.clone(),
        translated: false,
        user_data1: 0,
        user_data2: 0,
        buffer,
    };
    if resource.flags & RES_CUSTOM != 0 && resource.kind == T_DECAL {
        custom.resource.playernum = player;
        // The original reads through a null pointer when the file is missing.
        let file = custom.buffer.as_deref().unwrap_or_default();
        if flags & VALIDATED == 0 && !validate_decal(cvars, file, size) {
            return false;
        }
        if flags & IGNORE_INIT == 0 && (1024..=20480).contains(&size) {
            if init_decal(cvars, file, size).is_none() {
                return false;
            }
            custom.translated = true;
            custom.user_data2 = 1;
        }
    }
    list.insert(0, custom);
    true
}

/// The bytes to download, in all and by resourcetype_t. The map is model 1, and counts as t_world.
pub fn sizeof_resource_list<'a>(
    list: impl IntoIterator<Item = &'a PakResource>,
) -> (i32, [i32; RT_MAX]) {
    let mut total = 0i32;
    let mut sizes = [0i32; RT_MAX];
    for res in list {
        if res.kind >= RT_MAX as i32 {
            continue;
        }
        total = total.wrapping_add(res.download_size);
        let world = res.kind == T_MODEL && res.index == 1;
        let kind = if world { T_WORLD } else { res.kind as usize };
        // A type below 0 counts in the total only.
        if let Some(sum) = sizes.get_mut(kind) {
            *sum = sum.wrapping_add(res.download_size);
        }
    }
    (total, sizes)
}

/// The one picture of a logo.
struct Lump<'a> {
    data: &'a [u8],
    size: i32,
}

/// A number of the file, or of a lump of it. 0 where it has ended.
fn int(b: &[u8], at: i32) -> i32 {
    let at = usize::try_from(at).unwrap_or(usize::MAX);
    let byte = |i| b.get(at.saturating_add(i)).copied().unwrap_or(0);
    i32::from_le_bytes([byte(0), byte(1), byte(2), byte(3)])
}

/// Whether the file is a logo that a client can draw.
pub(crate) fn validate_decal(cvars: &mut Cvars, file: &[u8], size: i32) -> bool {
    match init_decal(cvars, file, size) {
        Some(lump) => validate_logo(cvars, &lump),
        None => false,
    }
}

/// The picture of the file, when the directory around it is right.
fn init_decal<'a>(cvars: &mut Cvars, file: &'a [u8], size: i32) -> Option<Lump<'a>> {
    if file.get(..4) != Some(b"WAD3") {
        con!(cvars, "Custom file doesn't have WAD3 id\n");
        return None;
    }
    let lumps = int(file, 4);
    if lumps != 1 {
        con!(cvars, "Custom file has wrong number of lumps {lumps}\n");
        return None;
    }
    let table = int(file, 8);
    if table < 1 {
        con!(cvars, "Custom file has bogus infotableofs {table}\n");
        return None;
    }
    let end = table.wrapping_add(LUMP_INFO_LEN);
    if end != size {
        con!(
            cvars,
            "Custom file has bogus infotableofs ( {end} > {size} )\n"
        );
        return None;
    }
    let at = int(file, table);
    let disk_size = int(file, table + 4);
    let size = int(file, table + 8);
    if size != disk_size {
        con!(
            cvars,
            "Custom file has mismatched lump size ( {size} vs. {disk_size} )\n"
        );
        return None;
    }
    if size < 1 {
        con!(cvars, "Custom file has bogus lump size {size}\n");
        return None;
    }
    if (at as u32) < WAD_HEADER_LEN {
        con!(cvars, "Custom file has bogus lump offset {at}\n");
        return None;
    }
    // A negative offset gets through this in the original, which then reads in front of the file.
    // So does a sum over 2^31, which stops the original for want of memory.
    if at < 0 || i64::from(size) + i64::from(at) > i64::from(table) {
        con!(cvars, "Custom file has bogus lump 0\n");
        return None;
    }
    let data = file.get(at as usize..).unwrap_or_default();
    let data = &data[..data.len().min(size as usize)];
    Some(Lump { data, size })
}

/// Whether the sizes, the offsets and the palette of a picture are right. The engine names every
/// logo tempdecal.wad.
fn validate_logo(cvars: &mut Cvars, lump: &Lump) -> bool {
    const WHO: &str = "Draw_ValidateCustomLogo";
    let large = cvars.float(CvarRef::Name("sv_tinyhlds_allow_large_sprays")) != 0.0;
    let max = if large { 256 } else { 64 };
    let width = int(lump.data, 16) as u32;
    let height = int(lump.data, 20) as u32;
    if !(1..=max).contains(&width) || !(1..=max).contains(&height) {
        cvars.con_dprintf(&format!(
            "{WHO}: Bad cached wad tex size {width}x{height} on tempdecal.wad\n"
        ));
        return false;
    }
    let mut pixels = (width * height) as i32;
    let size = pixels + (pixels >> 2) + (pixels >> 4) + (pixels >> 6);
    let has = lump.size.wrapping_add(EXTRA);
    if (size + MIPTEX_LEN) as u32 >= has as u32 {
        // The picture may still pass.
        con!(
            cvars,
            "{WHO}: Bad cached wad size {}/{has} on tempdecal.wad\n",
            size + MIPTEX_LEN
        );
    }
    let palette = int(lump.data, size + MIPTEX_LEN) & 0xffff;
    let offset = |i| int(lump.data, 24 + 4 * i);
    for i in 0..3 {
        if pixels.wrapping_add(offset(i)) != offset(i + 1) {
            con!(cvars, "{WHO}: Bad cached wad tempdecal.wad\n");
            return false;
        }
        pixels >>= 2;
    }
    if palette > 256 {
        con!(
            cvars,
            "{WHO}: Bad cached wad palette size {palette} on tempdecal.wad\n"
        );
        return false;
    }
    // The original goes on with a palette in front of its buffer, and reads it.
    let pixels = i64::from(offset(0)) + i64::from(size);
    if pixels + i64::from(palette + 2 * (palette + 1)) > i64::from(lump.size)
        || pixels + i64::from(EXTRA) + 2 < 0
    {
        con!(cvars, "{WHO}: Bad cached wad tempdecal.wad\n");
        return false;
    }
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::hashpak::add_lump;
    use crate::hashpak::tests::{announce, Folder};

    /// A logo of one picture with its smaller copies and a palette of 256 colours, in the layout
    /// of the files that a client makes.
    pub(crate) fn logo(width: u32, height: u32) -> Vec<u8> {
        let pixels = width * height;
        let mut lump = b"LOGO".to_vec();
        lump.resize(16, 0);
        for n in [
            width,
            height,
            40,
            40 + pixels,
            40 + pixels * 5 / 4,
            40 + pixels * 21 / 16,
        ] {
            lump.extend(n.to_le_bytes());
        }
        let pictures = pixels + (pixels >> 2) + (pixels >> 4) + (pixels >> 6);
        lump.extend((0..pictures).map(|i| i as u8));
        lump.extend(256u16.to_le_bytes());
        lump.extend((0..768 + 2).map(|i| i as u8));
        let size = (lump.len() as u32).to_le_bytes();
        let table = (12 + lump.len() as u32).to_le_bytes();
        let mut file = [&b"WAD3\x01\0\0\0"[..], &table, &lump].concat();
        file.extend([&12u32.to_le_bytes()[..], &size, &size, b"\x43\0\0\0LOGO"].concat());
        file.resize(file.len() + 12, 0);
        file
    }

    /// Offers the file as the logo of player 5. Returns the text and the customization.
    fn offer(f: &mut Folder, file: &[u8], flags: u8) -> (String, Option<Customization>) {
        f.write("tempdecal.wad", file);
        let res = announce("tempdecal.wad", file);
        let mut list = Vec::new();
        let mut added = false;
        let out = f.printed(|c, fs| {
            added = create_customization(c, fs, &mut list, &res, 5, flags);
        });
        assert_eq!(added, list.len() == 1);
        (out, list.pop())
    }

    #[test]
    fn a_good_logo_has_one_picture_and_its_player() {
        let mut f = Folder::new("logo");
        let file = logo(64, 64);
        let (out, custom) = offer(&mut f, &file, 0);
        let custom = custom.expect(&out);
        assert_eq!(out, "");
        assert_eq!(custom.resource.playernum, 5);
        assert!(custom.translated);
        assert_eq!((custom.user_data1, custom.user_data2), (0, 1));
        assert_eq!(custom.buffer, Some(file.clone()));
        // Over 20480 bytes it stays in the list, but counts no picture.
        let (_, custom) = offer(&mut f, &logo(128, 128), 0);
        assert_eq!(custom.unwrap().user_data2, 0);
        // From custom.hpk, the newest in front.
        let res = announce("tempdecal.wad", &file);
        let mut list = Vec::new();
        let from = |list: &mut Vec<_>, f: &mut Folder| {
            create_customization(&mut f.cvars, &f.fs, list, &res, 2, FROM_HPAK)
        };
        assert!(!from(&mut list, &mut f), "not uploaded yet");
        add_lump(&mut f.cvars, &f.fs, true, "custom.hpk", &res, &file);
        assert!(from(&mut list, &mut f));
        assert_eq!(list[0].buffer, Some(file));
    }

    #[test]
    fn large_logos_need_sv_tinyhlds_allow_large_sprays() {
        let mut f = Folder::new("large");
        let _ = f.cvars.set_string(CvarRef::Name("developer"), "1");
        assert!(offer(&mut f, &logo(256, 64), 0).1.is_some());
        let large = CvarRef::Name("sv_tinyhlds_allow_large_sprays");
        let _ = f.cvars.set_string(large, "0");
        assert!(offer(&mut f, &logo(64, 64), 0).1.is_some());
        assert_eq!(
            offer(&mut f, &logo(128, 64), 0),
            (
                "Draw_ValidateCustomLogo: Bad cached wad tex size 128x64 on tempdecal.wad\n".into(),
                None
            )
        );
    }

    #[test]
    fn a_logo_with_a_wrong_number_is_refused() {
        let mut f = Folder::new("wrong");
        let good = logo(64, 64);
        let table = good.len() - 32;
        let palette = 12 + 40 + 64 * 64 * 85 / 64;
        let bad_wad = "Draw_ValidateCustomLogo: Bad cached wad tempdecal.wad\n";
        for (at, bytes, text) in [
            (0, &b"WAD2"[..], "Custom file doesn't have WAD3 id\n"),
            (4, &[2], "Custom file has wrong number of lumps 2\n"),
            (table, &[11], "Custom file has bogus lump offset 11\n"),
            // The original reads in front of the file here.
            (table, &[0; 4], "Custom file has bogus lump offset 0\n"),
            (table, &[0, 0, 0, 0x80], "Custom file has bogus lump 0\n"),
            (table, &[255; 4], "Custom file has bogus lump 0\n"),
            (table, &[13], "Custom file has bogus lump 0\n"),
            (12 + 28, &[0], bad_wad),
            (
                palette,
                &[1, 1],
                "Draw_ValidateCustomLogo: Bad cached wad palette size 257 on tempdecal.wad\n",
            ),
        ] {
            let mut file = good.clone();
            file[at..at + bytes.len()].copy_from_slice(bytes);
            assert_eq!(offer(&mut f, &file, 0), (text.into(), None));
            // A file that was checked before is only asked for its directory.
            let checked = offer(&mut f, &file, VALIDATED | IGNORE_INIT);
            assert_eq!(checked.0, "");
            assert!(checked.1.is_some());
        }
        let set = |changes: &[(usize, i32)]| {
            let mut file = good.clone();
            for &(at, n) in changes {
                file[at..at + 4].copy_from_slice(&n.to_le_bytes());
            }
            file
        };
        // Both sizes of the lump, then the four offsets of the pictures.
        for (size, text) in [
            (0, "Custom file has bogus lump size 0\n"),
            (0x7fff_fff3, "Custom file has bogus lump 0\n"),
            (0x7fff_fff4, "Custom file has bogus lump 0\n"),
            (i32::MAX, "Custom file has bogus lump 0\n"),
        ] {
            let file = set(&[(table + 4, size), (table + 8, size)]);
            assert_eq!(offer(&mut f, &file, 0), (text.into(), None));
        }
        let pictures = 64 * 64 * 85 / 64;
        for (first, good) in [
            (-40, true),
            (-pictures - 26, true),
            (-pictures - 27, false),
            (-0x4000_0000, false),
            (i32::MAX - 6000, false),
        ] {
            let offsets = [0, 4096, 5120, 5376].map(|n| first + n);
            let file = set(&[0, 1, 2, 3].map(|i| (12 + 24 + 4 * i, offsets[i])));
            let (out, custom) = offer(&mut f, &file, 0);
            assert_eq!(out, if good { "" } else { bad_wad }, "{first}");
            assert_eq!(custom.is_some(), good);
        }
        // Any damage, and any length: no panic.
        let mut seed = 7u32;
        for _ in 0..3000 {
            let mut file = good.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let near = [0, 12, table][(seed >> 8) as usize % 3] + (seed >> 12) as usize % 40;
                if let Some(b) = file.get_mut(near) {
                    *b = (seed >> 24) as u8;
                }
            }
            if seed & 0x700 == 0 {
                file.truncate(1 + (seed >> 16) as usize % good.len());
            }
            offer(&mut f, &file, 0);
        }
        // Announced, but not there.
        let res = announce("gone.wad", &good);
        let mut list = Vec::new();
        assert!(!create_customization(
            &mut f.cvars,
            &f.fs,
            &mut list,
            &res,
            1,
            0
        ));
    }

    #[test]
    fn the_map_counts_as_world_and_unknown_types_not_at_all() {
        let res = |kind, index, download_size| PakResource {
            kind,
            index,
            download_size,
            ..announce("", &[])
        };
        let list = [
            res(2, 1, 10),
            res(2, 2, 20),
            res(3, 0, 5),
            res(8, 0, 100),
            res(i32::MAX, 0, 100),
        ];
        assert_eq!(
            sizeof_resource_list(&list),
            (35, [0, 0, 20, 5, 0, 0, 10, 0])
        );
    }
}
