//! Places: the names the bots use on the radio for parts of a map.

use gs_proto::text::Text as _;

/// The number of a place. [`UNDEFINED_PLACE`] is none.
pub type Place = u32;

pub const UNDEFINED_PLACE: Place = 0;
/// Matches any place in a search.
pub const ANY_PLACE: Place = 0xffff;

/// TheBotPhrases, the names read from BotChatter.db.
pub trait PlaceNames {
    /// True when the file named at least one place.
    fn is_valid(&self) -> bool;
    /// NameToID. [`UNDEFINED_PLACE`] for an unknown name.
    fn name_to_id(&self, name: &[u8]) -> Place;
    /// IDToName.
    fn id_to_name(&self, place: Place) -> Option<&[u8]>;
}

/// TheBotPhrases without a BotChatter.db. The mesh then uses its own names.
pub struct NoPhrases;

impl PlaceNames for NoPhrases {
    fn is_valid(&self) -> bool {
        false
    }

    fn name_to_id(&self, _: &[u8]) -> Place {
        UNDEFINED_PLACE
    }

    fn id_to_name(&self, _: Place) -> Option<&[u8]> {
        None
    }
}

/// The name to number lookup of the readers: the phrases, then the fallback names when the
/// phrases hold no places.
pub fn find_place(phrases: &dyn PlaceNames, name: &[u8]) -> Place {
    match phrases.name_to_id(name) {
        UNDEFINED_PLACE if !phrases.is_valid() => default_place(name),
        place => place,
    }
}

fn default_place(name: &[u8]) -> Place {
    let index = DEFAULT_PLACES
        .iter()
        .position(|place| place.raw().eq_ignore_ascii_case(name));
    index.map_or(UNDEFINED_PLACE, |i| i as Place + 1)
}

pub fn default_place_name(place: Place) -> Option<&'static [u8]> {
    let index = (place as usize).checked_sub(1)?;
    DEFAULT_PLACES.get(index).map(|name| name.as_bytes()) // lossy: the program's own names
}

/// The places a `.nav` file names. An area stores its place as a position in this list plus
/// one, so that the numbers of BotChatter.db can change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlaceDirectory {
    places: Vec<Place>,
}

impl PlaceDirectory {
    pub fn reset(&mut self) {
        self.places.clear();
    }

    fn is_known(&self, place: Place) -> bool {
        self.places.contains(&place)
    }

    pub fn entry(&self, place: Place) -> u16 {
        if place == UNDEFINED_PLACE {
            return 0;
        }
        let index = self.places.iter().position(|&p| p == place);
        index.map_or(0, |i| (i + 1) as u16)
    }

    pub fn add(&mut self, place: Place) {
        if place != UNDEFINED_PLACE && !self.is_known(place) {
            self.places.push(place);
        }
    }

    pub fn place(&self, entry: u16) -> Place {
        let index = usize::from(entry).checked_sub(1);
        index
            .and_then(|i| self.places.get(i).copied())
            .unwrap_or(UNDEFINED_PLACE)
    }

    /// A place without a name crashes the original. Here it gets an empty one.
    pub fn save(&self, phrases: &dyn PlaceNames, out: &mut Vec<u8>) {
        out.extend((self.places.len() as u16).to_le_bytes());
        for &place in &self.places {
            let mut name = phrases.id_to_name(place);
            if name.is_none() && !phrases.is_valid() {
                name = default_place_name(place);
            }
            let name = name.unwrap_or_default();
            out.extend((name.len() as u16).wrapping_add(1).to_le_bytes());
            out.extend(name);
            out.push(0);
        }
    }

    /// `None` for a directory that is cut short or holds a bad length.
    pub fn load(
        &mut self,
        file: &mut crate::file::NavReader,
        phrases: &dyn PlaceNames,
    ) -> Option<()> {
        const MAX_NAME: u16 = 256;
        for _ in 0..file.u16()? {
            let len = file.u16()?;
            if len == 0 || len > MAX_NAME {
                return None;
            }
            // The length counts the NUL at the end, and the original writes one there itself.
            let name = &file.take(usize::from(len))?[..usize::from(len) - 1];
            let name = name.split(|&b| b == 0).next().unwrap_or_default();
            self.add(find_place(phrases, name));
        }
        Some(())
    }
}

/// The names the mesh knows without a BotChatter.db (g_pszDefaultPlaceNames).
#[rustfmt::skip]
const DEFAULT_PLACES: [&str; 104] = [
    "BombsiteA", "BombsiteB", "BombsiteC", "Hostages", "HostageRescueZone", "VipRescueZone",
    "CTSpawn", "TSpawn", "Bridge", "Middle", "House", "Apartment", "Apartments", "Market",
    "Sewers", "Tunnel", "Ducts", "Village", "Roof", "Upstairs", "Downstairs", "Basement",
    "Crawlspace", "Kitchen", "Inside", "Outside", "Tower", "WineCellar", "Garage", "Courtyard",
    "Water", "FrontDoor", "BackDoor", "SideDoor", "BackWay", "FrontYard", "BackYard",
    "SideYard", "Lobby", "Vault", "Elevator", "DoubleDoors", "SecurityDoors", "LongHall",
    "SideHall", "FrontHall", "BackHall", "MainHall", "FarSide", "Windows", "Window", "Attic",
    "StorageRoom", "ProjectorRoom", "MeetingRoom", "ConferenceRoom", "ComputerRoom",
    "BigOffice", "LittleOffice", "Dumpster", "Airplane", "Underground", "Bunker", "Mines",
    "Front", "Back", "Rear", "Side", "Ramp", "Underpass", "Overpass", "Stairs", "Ladder",
    "Gate", "GateHouse", "LoadingDock", "GuardHouse", "Entrance", "VendingMachines", "Loft",
    "Balcony", "Alley", "BackAlley", "SideAlley", "FrontRoom", "BackRoom", "SideRoom",
    "Crates", "Truck", "Bedroom", "FamilyRoom", "Bathroom", "LivingRoom", "Den", "Office",
    "Atrium", "Entryway", "Foyer", "Stairwell", "Fence", "Deck", "Porch", "Patio", "Wall",
];
