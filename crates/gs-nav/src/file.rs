//! The `.nav` file of a map: reading, checking and writing it.

use std::collections::HashMap;

use crate::area::{
    portal_dir, ApproachInfo, HidingSpot, NavArea, SpotEncounter, SpotOrder, MAX_APPROACH_AREAS,
    SPOT_IN_COVER,
};
use crate::geom::{to_int, Extent, Vec3, HALF_HUMAN_HEIGHT};
use crate::mesh::{AreaId, NavMesh, SpotId};
use crate::places::{find_place, UNDEFINED_PLACE};
use crate::world::NavWorld;
use gs_hooks::shared_util::{fmt_g, shared_parse};
use gs_hooks::strtools::atoi;

/// The first four bytes of a `.nav` file.
pub const NAV_MAGIC_NUMBER: u32 = 0xFEED_FACE;
/// The version that [`NavMesh::save`] writes:
/// 1 has hiding spots as plain positions, 2 gives them numbers and flags, 3 adds the
/// encounters, 4 the size of the map file, and 5 the places.
pub const NAV_VERSION: u32 = 5;

/// What [`NavMesh::load`] returns (NavErrorType).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavErrorType {
    Ok,
    CantAccessFile,
    InvalidFile,
    BadFileVersion,
    CorruptData,
}

/// SteamFile: the rest of a file. A read past the end fails.
pub(crate) struct NavReader<'a>(&'a [u8]);

impl<'a> NavReader<'a> {
    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.bytes().map(u8::from_le_bytes)
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.bytes().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.bytes().map(u32::from_le_bytes)
    }

    fn f32(&mut self) -> Option<f32> {
        self.bytes().map(f32::from_le_bytes)
    }

    fn vec3(&mut self) -> Option<Vec3> {
        Some([self.f32()?, self.f32()?, self.f32()?])
    }
}

/// The area numbers in the file, until every area is there to look them up in.
struct Links {
    area: AreaId,
    connect: [Vec<u32>; 4],
    /// `here`, `prev`, `prev_to_here`, `next`, `here_to_next`.
    approach: Vec<(u32, u32, u8, u32, u8)>,
    encounters: Vec<EncounterLinks>,
}

struct EncounterLinks {
    from: u32,
    from_dir: u8,
    to: u32,
    to_dir: u8,
    /// The number of a spot, and `t`.
    spots: Vec<(u32, f32)>,
}

/// CONSOLE_ECHO prints into a buffer of 1024 bytes.
fn echo(world: &mut dyn NavWorld, text: &str) {
    world.console_echo(&gs_proto::text::cut(text, 1023));
}

fn bsp_filename(map: &str) -> String {
    format!("maps\\{map}.bsp")
}

fn nav_filename(map: &str) -> String {
    format!("maps\\{map}.nav")
}

fn corrupt(world: &mut dyn NavWorld, name: &str) -> NavErrorType {
    echo(
        world,
        &format!("ERROR: Navigation file '{name}' is corrupt.\n"),
    );
    NavErrorType::CorruptData
}

impl NavMesh {
    /// Reads `maps\<map>.nav`. A mesh that is already there stays. A reference to an area or a
    /// spot that does not exist only prints an error. Every count in the file is checked
    /// against the bytes that follow it, so a bad file cannot make the server run out of
    /// memory.
    pub fn load(&mut self, world: &mut dyn NavWorld) -> NavErrorType {
        if !self.order.is_empty() {
            return NavErrorType::Ok;
        }
        let map = world.map_name();
        let name = nav_filename(&map);
        self.destroy();
        self.directory.reset();
        self.next_area_id = 1;

        let Some(data) = world.load_file(&name) else {
            return NavErrorType::CantAccessFile;
        };
        let mut file = NavReader(&data);
        if file.u32() != Some(NAV_MAGIC_NUMBER) {
            echo(
                world,
                &format!("ERROR: Invalid navigation file '{name}'.\n"),
            );
            return NavErrorType::InvalidFile;
        }
        let Some(version) = file.u32().filter(|&version| version <= NAV_VERSION) else {
            echo(world, "ERROR: Unknown navigation file version.\n");
            return NavErrorType::BadFileVersion;
        };

        if version >= 4 {
            let Some(saved_size) = file.u32() else {
                return corrupt(world, &name);
            };
            if world.file_size(&bsp_filename(&map)) as u32 != saved_size {
                const OUT_OF_DATE: &str = "*** WARNING ***\n\
                    The AI navigation data is from a different version of this map.\n\
                    The CPU players will likely not perform well.\n";
                world.hint_to_all(OUT_OF_DATE);
                echo(world, "\n-----------------\n");
                echo(world, OUT_OF_DATE);
                echo(world, "-----------------\n\n");
            }
        }

        if version >= NAV_VERSION && self.directory.load(&mut file, world.phrases()).is_none() {
            self.directory.reset();
            return corrupt(world, &name);
        }

        let Some(count) = file.u32().filter(|&count| count > 0) else {
            return NavErrorType::InvalidFile;
        };

        let mut links = Vec::new();
        let mut lo = [9999999999.9f32; 2];
        let mut hi = [-9999999999.9f32; 2];
        for _ in 0..count {
            let Some(area_links) = self.read_area(&mut file, version) else {
                let error = corrupt(world, &name);
                self.destroy();
                self.directory.reset();
                return error;
            };
            let area = &self[area_links.area];
            if area.is_degenerate() {
                let [x, y, z] = area.center.map(|c| fmt_g(c.into()));
                let id = area.id as i32;
                echo(
                    world,
                    &format!("WARNING: Degenerate Navigation Area #{id} at ( {x}, {y}, {z} )\n"),
                );
            }
            for i in 0..2 {
                if area.extent.lo[i] < lo[i] {
                    lo[i] = area.extent.lo[i];
                }
                if area.extent.hi[i] > hi[i] {
                    hi[i] = area.extent.hi[i];
                }
            }
            links.push(area_links);
        }

        self.grid.initialize(lo, hi);
        let order = std::mem::take(&mut self.order);
        self.add_to_grid(&order);
        self.order = order;

        self.post_load(world, links);
        if version < NAV_VERSION {
            self.load_location_file(world, &format!("maps\\{map}.loc"));
        }
        self.build_ladders(world);
        NavErrorType::Ok
    }

    /// Adds one area to the list. `None` when the file ends too early.
    fn read_area(&mut self, file: &mut NavReader, version: u32) -> Option<Links> {
        let spare_id = self.take_area_id();
        let id = file.u32()?;
        if id >= self.next_area_id {
            self.next_area_id = id.wrapping_add(1);
        }
        let attributes = file.u8()?;
        let extent = Extent {
            lo: file.vec3()?,
            hi: file.vec3()?,
        };
        let mut area = NavArea::new(spare_id, extent, file.f32()?, file.f32()?);
        area.id = id;
        area.attributes = attributes;

        let mut connect: [Vec<u32>; 4] = Default::default();
        for side in &mut connect {
            for _ in 0..file.u32()? {
                side.push(file.u32()?);
            }
        }

        for _ in 0..file.u8()? {
            let spot = if version == 1 {
                let pos = file.vec3()?;
                HidingSpot {
                    id: self.take_spot_id(),
                    pos,
                    flags: SPOT_IN_COVER,
                }
            } else {
                self.read_spot(file)?
            };
            area.hiding_spots.push(SpotId::new(self.spots.len()));
            self.spots.push(spot);
        }

        let mut approach = Vec::new();
        for _ in 0..file
            .u8()
            .filter(|&n| usize::from(n) <= MAX_APPROACH_AREAS)?
        {
            approach.push((
                file.u32()?,
                file.u32()?,
                file.u8()?,
                file.u32()?,
                file.u8()?,
            ));
        }

        let mut encounters = Vec::new();
        for _ in 0..file.u32()? {
            if version < 3 {
                // Old encounters are no use: two areas, two points, and spots of 16 bytes.
                file.take(2 * 4 + 6 * 4)?;
                for _ in 0..file.u8()? {
                    file.take(16)?;
                }
                continue;
            }
            let (from, from_dir) = (file.u32()?, file.u8()?);
            let (to, to_dir) = (file.u32()?, file.u8()?);
            let mut spots = Vec::new();
            for _ in 0..file.u8()? {
                spots.push((file.u32()?, f32::from(file.u8()?) / 255.0));
            }
            encounters.push(EncounterLinks {
                from,
                from_dir,
                to,
                to_dir,
                spots,
            });
        }

        if version >= NAV_VERSION {
            area.place = self.directory.place(file.u16()?);
        }
        Some(Links {
            area: self.push_area(area),
            connect,
            approach,
            encounters,
        })
    }

    fn read_spot(&mut self, file: &mut NavReader) -> Option<HidingSpot> {
        let spot = HidingSpot {
            id: file.u32()?,
            pos: file.vec3()?,
            flags: file.u8()?,
        };
        if spot.id >= self.next_spot_id {
            self.next_spot_id = spot.id.wrapping_add(1);
        }
        Some(spot)
    }

    fn take_spot_id(&mut self) -> u32 {
        let id = self.next_spot_id;
        self.next_spot_id = id.wrapping_add(1);
        id
    }

    /// for every area: turns the numbers of the file into ids. The caller ignores the errors, as in
    /// the original, so they are only printed.
    fn post_load(&mut self, world: &mut dyn NavWorld, links: Vec<Links>) {
        // GetHidingSpotByID takes the first spot with a number.
        let mut spot_ids = HashMap::new();
        for (i, spot) in self.spots.iter().enumerate() {
            spot_ids.entry(spot.id).or_insert_with(|| SpotId::new(i));
        }

        // Every area is held against every other one: the boxes alone are far less to read.
        let extents: Vec<_> = self.areas().map(|(id, area)| (id, area.extent)).collect();

        for links in links {
            let mut missing = |what: &str| {
                echo(world, &format!("ERROR: Corrupt navigation data. {what}\n"));
            };
            let connect = links.connect.map(|side| {
                let connect = |number| {
                    let area = self.area_by_number(number);
                    if number != 0 && area.is_none() {
                        missing("Cannot connect Navigation Areas.");
                    }
                    area
                };
                side.into_iter().map(connect).collect()
            });

            // The original has an error for a missing area here too, but never prints it: the
            // number and the pointer share their memory, so its test sees the null pointer it just
            // wrote.
            let approach = links
                .approach
                .into_iter()
                .map(
                    |(here, prev, prev_to_here, next, here_to_next)| ApproachInfo {
                        here: self.area_by_number(here),
                        prev: self.area_by_number(prev),
                        prev_to_here,
                        next: self.area_by_number(next),
                        here_to_next,
                    },
                )
                .collect();

            let mut encounters = Vec::with_capacity(links.encounters.len());
            for file in links.encounters {
                let mut find = |number, which| {
                    let area = self.area_by_number(number);
                    if area.is_none() {
                        missing(&format!(
                            "Missing \"{which}\" Navigation Area for Encounter Spot."
                        ));
                    }
                    area
                };
                let mut encounter = SpotEncounter {
                    from: find(file.from, "from"),
                    from_dir: file.from_dir,
                    to: find(file.to, "to"),
                    to_dir: file.to_dir,
                    ..SpotEncounter::default()
                };
                if let (Some(from), Some(to)) = (encounter.from, encounter.to) {
                    let eyes = |there: AreaId, dir: u8| {
                        let there = &self[there];
                        let ([x, y], _) = self[links.area].portal_center(there, portal_dir(dir));
                        [
                            x,
                            y,
                            (there.z_at(x, y) + f64::from(HALF_HUMAN_HEIGHT)) as f32,
                        ]
                    };
                    encounter.path.to = eyes(to, file.to_dir);
                    encounter.path.from = eyes(from, file.from_dir);
                }
                for (number, t) in file.spots {
                    let spot = spot_ids.get(&number).copied();
                    if spot.is_none() {
                        missing("Missing Hiding Spot");
                    }
                    encounter.spots.push(SpotOrder { t, spot });
                }
                encounters.push(encounter);
            }

            let overlap = {
                let extent = self[links.area].extent;
                extents
                    .iter()
                    .filter(|(id, other)| *id != links.area && extent.overlaps(other))
                    .map(|(id, _)| *id)
                    .collect()
            };

            let area = self.area_mut(links.area);
            area.connect = connect;
            area.approach = approach;
            area.encounters = encounters;
            area.overlap = overlap;
        }
    }

    /// The places of an old mesh: a text file with a list of names, then pairs of an area and a
    /// position in the list. A position past the end of the list reads other memory in the
    /// original. Here it is no place.
    fn load_location_file(&mut self, world: &mut dyn NavWorld, name: &str) {
        let Some(data) = world.load_file(name) else {
            return;
        };
        echo(world, &format!("Loading legacy 'location file' '{name}'\n"));

        let mut token = Vec::new();
        let mut rest = shared_parse(&data, &mut token).unwrap_or_default();
        let count = atoi(&token);
        if count == 0 {
            return;
        }
        let mut directory = Vec::new();
        for _ in 0..count {
            let Some(after) = shared_parse(rest, &mut token) else {
                rest = &[];
                break;
            };
            rest = after;
            directory.push(find_place(world.phrases(), &token));
        }
        while let Some(after) = shared_parse(rest, &mut token) {
            let area = self.area_by_number(atoi(&token) as u32);
            rest = shared_parse(after, &mut token).unwrap_or_default();
            let index = (atoi(&token) as u32).checked_sub(1);
            let place = index.and_then(|i| directory.get(i as usize).copied());
            if let Some(area) = area {
                self.area_mut(area).place = place.unwrap_or(UNDEFINED_PLACE);
            }
        }
    }

    /// The bytes of the `.nav` file. The caller creates the file first, because the original prints
    /// nothing when it cannot.
    pub fn save(&mut self, world: &mut dyn NavWorld) -> Vec<u8> {
        let bsp = bsp_filename(&world.map_name());
        let bsp_size = world.file_size(&bsp) as u32;
        echo(
            world,
            &format!("Size of bsp file '{bsp}' is {bsp_size} bytes.\n"),
        );

        let mut out = Vec::new();
        for number in [NAV_MAGIC_NUMBER, NAV_VERSION, bsp_size] {
            out.extend(number.to_le_bytes());
        }
        let mut directory = std::mem::take(&mut self.directory);
        directory.reset();
        for (_, area) in self.areas() {
            directory.add(area.place);
        }
        directory.save(world.phrases(), &mut out);
        self.directory = directory;

        out.extend((self.order.len() as u32).to_le_bytes());
        for &id in &self.order {
            self.write_area(id, world, &mut out);
        }
        out
    }

    /// An area or a spot that does not exist gets the number 0. The original crashes on such a
    /// connection.
    fn write_area(&self, id: AreaId, world: &mut dyn NavWorld, out: &mut Vec<u8>) {
        let area = &self[id];
        let number = |id: Option<AreaId>| {
            let area = id.and_then(|id| self.get(id));
            area.map_or(0, |area| area.id).to_le_bytes()
        };
        let floats = |out: &mut Vec<u8>, values: &[f32]| {
            out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        };

        out.extend(area.id.to_le_bytes());
        out.push(area.attributes);
        floats(out, &area.extent.lo);
        floats(out, &area.extent.hi);
        floats(out, &[area.ne_z, area.sw_z]);
        for side in &area.connect {
            out.extend((side.len() as u32).to_le_bytes());
            out.extend(side.iter().flat_map(|&to| number(to)));
        }

        out.push(save_count(world, area, area.hiding_spots.len(), "hiding"));
        for &spot in area.hiding_spots.iter().take(255) {
            // HidingSpot::Save.
            let spot = &self[spot];
            out.extend(spot.id.to_le_bytes());
            floats(out, &spot.pos);
            out.push(spot.flags);
        }

        out.push(area.approach.len() as u8);
        if world.bot_debug() {
            let text = format!("  m_approachCount = {}\n", area.approach.len());
            echo(world, &text);
        }
        for info in &area.approach {
            out.extend(number(info.here));
            out.extend(number(info.prev));
            out.push(info.prev_to_here);
            out.extend(number(info.next));
            out.push(info.here_to_next);
        }

        out.extend((area.encounters.len() as u32).to_le_bytes());
        if world.bot_debug() {
            let count = area.encounters.len();
            echo(world, &format!("  m_spotEncounterList.size() = {count}\n"));
        }
        for encounter in &area.encounters {
            out.extend(number(encounter.from));
            out.push(encounter.from_dir);
            out.extend(number(encounter.to));
            out.push(encounter.to_dir);
            out.push(save_count(world, area, encounter.spots.len(), "encounter"));
            for order in encounter.spots.iter().take(255) {
                let spot = order.spot.map_or(0, |spot| self[spot].id);
                out.extend(spot.to_le_bytes());
                out.push(to_int(255.0 * f64::from(order.t)) as u8);
            }
        }
        out.extend(self.directory.entry(area.place).to_le_bytes());
    }
}

/// The count byte of a spot list, with the warning for a list that does not fit.
fn save_count(world: &mut dyn NavWorld, area: &NavArea, len: usize, what: &str) -> u8 {
    u8::try_from(len).unwrap_or_else(|_| {
        let id = area.id as i32;
        echo(
            world,
            &format!("Warning: NavArea #{id}: Truncated {what} spot list to 255\n"),
        );
        255
    })
}

/// Checks the header of `maps\<map>.nav` and prints the result.
pub fn sanity_check(world: &mut dyn NavWorld, map: Option<&str>) {
    let text = match map {
        Some(map) => check_header(world, map),
        None => "ERROR: navigation file not specified.\n".to_owned(),
    };
    echo(world, &text);
}

fn check_header(world: &mut dyn NavWorld, map: &str) -> String {
    let name = nav_filename(map);
    let Some(data) = world.load_file(&name) else {
        return format!("ERROR: navigation file {name} does not exist.\n");
    };
    let mut file = NavReader(&data);
    if file.u32() != Some(NAV_MAGIC_NUMBER) {
        return format!("ERROR: Invalid navigation file '{name}'.\n");
    }
    let Some(version) = file.u32().filter(|&version| version <= NAV_VERSION) else {
        return format!("ERROR: Unknown version in navigation file {name}.\n");
    };
    if version >= 4 {
        // The original compares a variable it never set when the file ends here.
        let saved_size = file.u32().unwrap_or(0);
        if saved_size == 0 {
            return format!("ERROR: No map corresponds to navigation file {name}.\n");
        }
        if world.file_size(&bsp_filename(map)) as u32 != saved_size {
            return format!("ERROR: Out-of-date navigation data in navigation file {name}.\n");
        }
    }
    format!("navigation file {name} passes the sanity check.\n")
}
