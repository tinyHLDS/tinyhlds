//! What the bots know of the map: the navigation mesh, the scenario and its zones.

use gs_hooks::surface::{EngineApi, EntField, EntVars, TraceResult};
use gs_nav::{
    closest_hostage, closest_player, AreaId, DangerMap, Extent, LadderBox, NavErrorType, NavMesh,
    NavPlayer, NavSearch, NavWorld, Obstacle, Place, PlaceNames, Vec3,
};
use gs_proto::text::Text as _;

use super::gamestate::MAX_HOSTAGES;
use super::host::World;
use super::util::{self, echo};
use super::{random_spawns, Walker};
use crate::spawnpoints::SpawnPoint;

/// CCSBotManager::MAX_ZONES.
pub const MAX_ZONES: usize = 4;
/// CCSBotManager::MAX_ZONE_NAV_AREAS.
const MAX_ZONE_NAV_AREAS: usize = 16;
/// More than the edicts of any server (`gpGlobals->maxEntities`).
const MAX_ENTITIES: u16 = 8192;
/// MAX_CLIENTS.
pub(super) const MAX_PLAYERS: usize = 32;

/// GameScenarioType.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scenario {
    #[default]
    Deathmatch,
    DefuseBomb,
    RescueHostages,
    EscortVip,
    Escape,
}

/// CCSBotManager::Zone: a place the round is about.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zone {
    /// m_index: its place in `MapKnowledge::zones`.
    pub index: u8,
    pub entity: u16,
    /// The first areas of the mesh that overlap the zone.
    pub areas: Vec<AreaId>,
    pub center: Vec3,
    /// The zone is a range around a point entity.
    pub is_legacy: bool,
    pub extent: Extent,
}

/// Whether an area overlaps a zone. The caller stops at MAX_ZONE_NAV_AREAS.
fn overlap(area: &Extent, zone: &Extent) -> bool {
    (0..3).all(|i| area.hi[i] >= zone.lo[i] && area.lo[i] <= zone.hi[i])
}

/// The map as the bots of this level know it.
#[derive(Default)]
pub struct MapKnowledge {
    pub nav: NavMesh,
    /// The scenario of the map. `BotManager::scenario` is the one the bots play.
    pub scenario: Scenario,
    /// At most `MAX_ZONES`.
    pub zones: Vec<Zone>,
    /// What a search for a path needs, kept for the next one.
    pub(crate) search: NavSearch,
    /// Where bots of each team died.
    pub(super) danger: DangerMap,
    /// When each team last had a bot in an area, by its number: m_clearedTimestamp.
    pub(super) cleared: Vec<[f32; 2]>,
    /// Where the brush entities that move can be.
    moving: Vec<Extent>,
    /// m_isMapDataLoaded: the bot manager loads once per level, also when that fails.
    is_asked: bool,
    /// The mesh is there.
    pub(super) is_loaded: bool,
    /// The info_spawn_point entities of the load, until the game takes them.
    pub(crate) spawns: Vec<SpawnPoint>,
}

impl MapKnowledge {
    /// The bot manager asks for its explanatory diagnostics; the improved-hostage call is the
    /// global loader and only emits its own malformed-file diagnostics, on each attempt.
    /// A mesh that the manager loaded makes the info_spawn_point entities, see `random_spawns`.
    pub(crate) fn load(
        &mut self,
        eng: &mut dyn EngineApi,
        phrases: &dyn PlaceNames,
        manager_errors: bool,
    ) {
        if manager_errors && std::mem::replace(&mut self.is_asked, true) || self.is_loaded {
            return;
        }
        self.find_moving_brushes(eng);
        let status = self.nav.load(&mut Level::of(eng, phrases));
        let reason = match status {
            NavErrorType::Ok => {
                self.is_loaded = true;
                self.determine_scenario(eng);
                if manager_errors {
                    self.spawns = random_spawns::make(eng, &self.nav);
                }
                return;
            }
            NavErrorType::CantAccessFile => "\tNavigation file not found or access denied.\n",
            NavErrorType::InvalidFile => "\tInvalid navigation file format.\n",
            NavErrorType::BadFileVersion => "\tBad navigation file version.\n",
            NavErrorType::CorruptData => "\tCorrupted navigation data detected.\n",
        };
        if !manager_errors {
            return;
        }
        let map = eng.map_name().to_string();
        echo(
            eng,
            &format!("ERROR: Failed to load 'maps/{map}.nav' file navigation map!\n"),
        );
        echo(eng, reason);
        if status != NavErrorType::CantAccessFile {
            echo(
                eng,
                "\tTry regenerating it using the command: bot_nav_analyze\n",
            );
        }
    }

    /// Fills `moving`. Left out are what nobody ever collides with and what only stops to be
    /// there, see `path::before_brush_change`.
    fn find_moving_brushes(&mut self, eng: &dyn EngineApi) {
        // Beyond the sides of a door that its `lip` makes open further than its own size.
        const LIP: f32 = 128.0;
        self.moving.clear();
        for ent in 1..MAX_ENTITIES {
            let Some(v) = eng.ent(ent) else { continue };
            let reach = match v.classname.as_str() {
                "func_wall" | "func_breakable" | "func_illusionary" | "func_ladder"
                | "func_water" | "func_buyzone" | "func_bomb_target" => continue,
                class if class.starts_with("trigger_") || !v.model.starts_with('*') => continue,
                "func_wall_toggle" => 0.0,
                "func_door" | "func_door_rotating" | "func_button" | "func_rot_button" => {
                    LIP + v.size.iter().sum::<f32>()
                }
                // Trains, lifts and what a player can push go anywhere.
                _ => f32::INFINITY,
            };
            self.moving.push(Extent {
                lo: v.absmin.map(|c| c - reach),
                hi: v.absmax.map(|c| c + reach),
            });
        }
    }

    /// Whether a brush entity can move through the box.
    pub(super) fn has_moving_brush(&self, reach: &Extent) -> bool {
        self.moving.iter().any(|it| reach.touches(it.lo, it.hi))
    }

    /// The last entity that names a scenario decides it.
    pub(crate) fn determine_scenario(&mut self, eng: &mut dyn EngineApi) {
        self.zones.clear();
        self.scenario = Scenario::Deathmatch;
        for ent in 1..MAX_ENTITIES {
            let Some(v) = eng.ent(ent) else { continue };
            // The scenario, and whether the entity is a zone and then a legacy one.
            let (scenario, zone) = match v.classname.as_str() {
                "func_bomb_target" => (Scenario::DefuseBomb, Some(false)),
                "info_bomb_target" => (Scenario::DefuseBomb, Some(true)),
                "func_hostage_rescue" => (Scenario::RescueHostages, Some(false)),
                "info_hostage_rescue" => (Scenario::RescueHostages, Some(true)),
                "hostage_entity" => (Scenario::RescueHostages, None),
                "func_vip_safetyzone" => (Scenario::EscortVip, Some(false)),
                "func_escapezone" => (Scenario::Escape, Some(false)),
                _ => continue,
            };
            self.scenario = scenario;
            let Some(is_legacy) = zone else { continue };
            if self.zones.len() < MAX_ZONES {
                let zone = new_zone(self.zones.len(), ent, v, is_legacy);
                self.zones.push(zone);
            } else {
                echo(eng, "Warning: Too many zones, some will be ignored.\n");
            }
        }
        // Some old maps rescue hostages at the info_player_start entities.
        if self.zones.is_empty() && self.scenario == Scenario::RescueHostages {
            let mut last = None;
            while self.zones.len() < MAX_ZONES {
                last = eng.find_entity_by_string(last, EntField::ClassName, "info_player_start");
                let Some((ent, v)) = last.and_then(|ent| Some((ent, eng.ent(ent)?))) else {
                    break;
                };
                self.zones.push(new_zone(self.zones.len(), ent, v, true));
            }
        }
        for zone in &mut self.zones {
            let (areas, extent) = (self.nav.areas(), &zone.extent);
            zone.areas = areas
                .filter(|(_, area)| overlap(&area.extent, extent))
                .map(|(id, _)| id)
                .take(MAX_ZONE_NAV_AREAS)
                .collect();
        }
    }

    /// The place of the area at `pos`, or of the closest one.
    pub(crate) fn place_at(
        &self,
        eng: &mut dyn EngineApi,
        phrases: &dyn PlaceNames,
        pos: Vec3,
    ) -> Place {
        self.nav.place_at(pos, &mut Level::of(eng, phrases))
    }

    pub fn zone_at(&self, pos: Vec3) -> Option<&Zone> {
        self.zones.iter().find(|zone| zone.extent.contains(pos))
    }

    pub fn closest_zone(&self, pos: Vec3) -> Option<&Zone> {
        let (mut close, mut close_range_sq) = (None, 1e9_f64);
        for zone in &self.zones {
            let squared = |i: usize| {
                let side = f64::from(zone.center[i]) - f64::from(pos[i]);
                side * side
            };
            let range_sq = squared(0) + squared(1) + squared(2);
            if range_sq < close_range_sq {
                (close, close_range_sq) = (Some(zone), range_sq);
            }
        }
        close
    }

    pub fn random_area_in_zone(&self, eng: &mut dyn EngineApi, zone: &Zone) -> Option<AreaId> {
        let last = zone.areas.len().checked_sub(1)?;
        let pick = eng.random_long(0, last as i32);
        zone.areas.get(pick as usize).copied()
    }

    pub fn random_zone(&self, eng: &mut dyn EngineApi) -> Option<&Zone> {
        let last = self.zones.len().checked_sub(1)?;
        self.zones.get(eng.random_long(0, last as i32) as usize)
    }

    pub fn random_position_in_zone(&self, eng: &mut dyn EngineApi, zone: &Zone) -> Option<Vec3> {
        let area = self.nav.get(self.random_area_in_zone(eng, zone)?)?;
        if zone.is_legacy {
            return Some(area.closest_point(zone.center));
        }
        let (area_extent, extent) = (area.extent, &zone.extent);
        let [x, y] = [0, 1].map(|i| {
            let lo = area_extent.lo[i].max(extent.lo[i]);
            let hi = area_extent.hi[i].min(extent.hi[i]);
            ((f64::from(lo) + f64::from(hi)) / 2.0) as f32
        });
        Some([x, y, area.z_at(x, y) as f32])
    }
}

fn new_zone(index: usize, entity: u16, v: &EntVars, is_legacy: bool) -> Zone {
    const LEGACY_RANGE: f32 = 256.0;
    /// The zone reaches this much further up and down, so that it meets the floor.
    const Z_FUDGE: f32 = 50.0;
    let (center, mut extent) = if is_legacy {
        let extent = Extent {
            lo: v.origin.map(|c| c - LEGACY_RANGE),
            hi: v.origin.map(|c| c + LEGACY_RANGE),
        };
        (v.origin, extent)
    } else {
        let middle = |i: usize| ((f64::from(v.absmax[i]) + f64::from(v.absmin[i])) / 2.0) as f32;
        let extent = Extent {
            lo: v.absmin,
            hi: v.absmax,
        };
        ([middle(0), middle(1), middle(2)], extent)
    };
    extent.lo[2] -= Z_FUDGE;
    extent.hi[2] += Z_FUDGE;
    Zone {
        index: index as u8,
        entity,
        areas: Vec::new(),
        center,
        is_legacy,
        extent,
    }
}

/// The level, as the mesh sees it while it loads or looks for a place.
pub(crate) struct Level<'a> {
    pub(super) eng: &'a mut dyn EngineApi,
    pub(super) phrases: &'a dyn PlaceNames,
    people: Option<&'a People>,
    /// s_iBeamSprite, where the beams are for everybody to see.
    sprite: Option<u16>,
    /// The bot that learns the map, while one does.
    pub(super) walker: Option<Walker>,
}

/// Who may stand on a hiding spot: the living players in slot order, and the hostages.
#[derive(Default)]
pub(super) struct People {
    players: [(u16, Vec3); MAX_PLAYERS],
    player_count: usize,
    hostages: [(u16, Vec3); MAX_HOSTAGES],
    hostage_count: usize,
}

impl People {
    pub(super) fn of(world: &World<'_>) -> People {
        let World { state, actors, eng } = world;
        let mut people = People::default();
        for (ent, _) in util::in_game(*eng, actors.players) {
            if let (true, Some(v)) = (util::is_alive(*eng, ent), eng.ent(ent)) {
                people.players[people.player_count] = (ent, v.origin);
                people.player_count += 1;
            }
        }
        for &ent in state.hostages.keys().take(MAX_HOSTAGES) {
            if let Some(v) = eng.ent(ent) {
                people.hostages[people.hostage_count] = (ent, v.origin);
                people.hostage_count += 1;
            }
        }
        people
    }

    pub(super) fn players(&self) -> &[(u16, Vec3)] {
        &self.players[..self.player_count]
    }
}

impl<'a> Level<'a> {
    pub(crate) fn of(eng: &'a mut dyn EngineApi, phrases: &'a dyn PlaceNames) -> Level<'a> {
        Level {
            eng,
            phrases,
            people: None,
            sprite: None,
            walker: None,
        }
    }

    /// The level with the beams of a debug view.
    pub(super) fn walked(mut self, walker: Walker) -> Level<'a> {
        self.walker = Some(walker);
        self
    }

    pub(super) fn drawn(self, sprite: u16) -> Level<'a> {
        Level {
            sprite: Some(sprite),
            ..self
        }
    }

    /// The level with everybody in it, for a search for a free hiding spot.
    pub(super) fn with(self, people: &'a People) -> Level<'a> {
        Level {
            people: Some(people),
            ..self
        }
    }
}

impl NavWorld for Level<'_> {
    fn trace_line(
        &mut self,
        start: Vec3,
        end: Vec3,
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        self.eng.trace_line(start, end, flags, ignore)
    }

    fn obstacle(&mut self, entity: u16) -> Obstacle {
        match self.eng.ent(entity) {
            Some(v) => match v.classname.as_str() {
                "func_door" | "func_door_rotating" => Obstacle::Door,
                "func_breakable" if v.takedamage == 1 => Obstacle::Breakable,
                _ => Obstacle::Other,
            },
            None => Obstacle::Other,
        }
    }

    fn ladders(&mut self) -> Vec<LadderBox> {
        let mut ladders = Vec::new();
        let mut last = None;
        loop {
            last = self
                .eng
                .find_entity_by_string(last, EntField::ClassName, "func_ladder");
            let Some((entity, v)) = last.and_then(|ent| Some((ent, self.eng.ent(ent)?))) else {
                return ladders;
            };
            ladders.push(LadderBox {
                entity,
                abs_min: v.absmin,
                abs_max: v.absmax,
            });
        }
    }

    fn random_long(&mut self, low: i32, high: i32) -> i32 {
        self.eng.random_long(low, high)
    }

    fn map_name(&mut self) -> String {
        self.eng.map_name().to_string()
    }

    fn load_file(&mut self, name: &str) -> Option<Vec<u8>> {
        self.eng.load_file(&name.replace('\\', "/"))
    }

    fn file_size(&mut self, name: &str) -> i32 {
        self.load_file(name).map_or(-1, |data| data.len() as i32)
    }

    fn console_echo(&mut self, text: &str) {
        echo(self.eng, text);
    }

    fn alert_console(&mut self, text: &str) {
        let kind = gs_hooks::surface::AlertType::Console;
        self.eng.alert_message(kind, &text.raw());
    }

    /// Nobody is in the game while the level loads. A learner keeps the text for later.
    fn hint_to_all(&mut self, text: &str) {
        if let Some(walker) = &mut self.walker {
            walker.hint = Some(text.to_string());
        }
    }

    fn bot_debug(&mut self) -> bool {
        false
    }

    fn phrases(&self) -> &dyn PlaceNames {
        self.phrases
    }

    /// Without a team: no search of the bots asks for one.
    fn closest_player(&mut self, pos: Vec3, _: Option<i32>) -> Option<(u16, f32)> {
        closest_player(self.people?.players().iter().copied(), pos)
    }

    fn closest_hostage(&mut self, pos: Vec3) -> Option<(u16, f64)> {
        let people = self.people?;
        closest_hostage(people.hostages[..people.hostage_count].iter().copied(), pos)
    }
    fn max_clients(&mut self) -> u16 {
        self.eng.max_clients()
    }
    fn player(&mut self, _: u16) -> Option<NavPlayer> {
        None
    }
    fn beam(&mut self, from: Vec3, to: Vec3, lifetime: i32, color: [u8; 3]) {
        if let Some(sprite) = self.sprite {
            util::draw_beam_points(self.eng, sprite, [from, to], lifetime as u8, color);
        }
    }
}
