//! Learns a real map and compares the file with the one that the first bot of the original server
//! made, without a .nav file in its maps folder. Use the published Linux builds of the original
//! engine and game for that server: another compiler rounds at other points, and then a few areas
//! differ.
//!
//! Run in release:
//!   TINYHLDS_LEARN_MAP=<game folder>/maps/<map>.bsp TINYHLDS_LEARN_NAV=<that file> \
//!       cargo test -q --release -p gs-cstrike --test learn_map -- --ignored --nocapture

use std::path::PathBuf;

use gs_cstrike::Game;
use gs_engine::fs::GameFs;
use gs_engine::spawn::{Server, Sv};
use gs_engine::world::trace_line;
use gs_hooks::surface::{EntVars, TraceResult};
use gs_nav::*;

struct World<'a> {
    sv: &'a Sv,
    map: String,
    bsp_size: i32,
    learner: Learner,
    now: f32,
    /// The .nav file on the disk.
    file: Option<Vec<u8>>,
}

impl World<'_> {
    fn entities(&self) -> impl Iterator<Item = (u16, &EntVars)> {
        let used = &self.sv.edicts.edicts[..self.sv.edicts.num_edicts];
        (0..).zip(used.iter().filter(|e| !e.free).map(|e| &e.v))
    }
}

impl NavWorld for World<'_> {
    fn trace_line(
        &mut self,
        start: Vec3,
        end: Vec3,
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        trace_line(
            self.sv.world.as_deref(),
            self.sv.models.model_refs(),
            &self.sv.edicts,
            start,
            end,
            flags,
            ignore,
        )
    }

    fn obstacle(&mut self, entity: u16) -> Obstacle {
        let vars = &self.sv.edicts.edicts[usize::from(entity)].v;
        match vars.classname.as_str() {
            "func_door" | "func_door_rotating" => Obstacle::Door,
            "func_breakable" if vars.takedamage == 1 => Obstacle::Breakable,
            _ => Obstacle::Other,
        }
    }

    fn ladders(&mut self) -> Vec<LadderBox> {
        let ladders = self
            .entities()
            .filter(|(_, v)| v.classname == "func_ladder");
        ladders
            .map(|(entity, v)| LadderBox {
                entity,
                abs_min: v.absmin,
                abs_max: v.absmax,
            })
            .collect()
    }

    fn map_name(&mut self) -> String {
        self.map.clone()
    }

    fn load_file(&mut self, _: &str) -> Option<Vec<u8>> {
        self.file.clone()
    }

    fn file_size(&mut self, _: &str) -> i32 {
        self.bsp_size
    }

    fn console_echo(&mut self, text: &str) {
        print!("{text}");
    }

    fn alert_console(&mut self, _: &str) {}

    fn hint_to_all(&mut self, _: &str) {}

    fn bot_debug(&mut self) -> bool {
        false
    }

    fn phrases(&self) -> &dyn PlaceNames {
        &NoPhrases
    }

    fn random_long(&mut self, _: i32, _: i32) -> i32 {
        unreachable!()
    }
    fn closest_player(&mut self, _: Vec3, _: Option<i32>) -> Option<(u16, f32)> {
        unreachable!()
    }
    fn closest_hostage(&mut self, _: Vec3) -> Option<(u16, f64)> {
        unreachable!()
    }
    fn max_clients(&mut self) -> u16 {
        unreachable!()
    }
    fn player(&mut self, _: u16) -> Option<NavPlayer> {
        unreachable!()
    }
    fn beam(&mut self, _: Vec3, _: Vec3, _: i32, _: [u8; 3]) {
        unreachable!()
    }
}

impl LearnWorld for World<'_> {
    fn time(&mut self) -> f32 {
        self.now += 0.01;
        self.now
    }

    fn quicksave(&mut self) -> bool {
        false
    }

    fn learner(&mut self) -> Learner {
        self.learner
    }

    fn set_origin(&mut self, origin: Vec3) {
        self.learner.origin = origin;
    }

    fn progress(&mut self, _: Progress) {}

    fn game_dir(&mut self) -> String {
        "cstrike".into()
    }

    fn begin_file(&mut self, name: &str) -> bool {
        assert_eq!(name, format!("cstrike/maps/{}.nav", self.map));
        true
    }

    fn finish_file(&mut self, data: &[u8]) {
        self.file = Some(data.to_vec());
    }
}

fn file(variable: &str) -> PathBuf {
    let name = std::env::var_os(variable);
    name.unwrap_or_else(|| panic!("{variable} is not set"))
        .into()
}

#[test]
#[ignore = "needs a map and its .nav file: run in release with TINYHLDS_LEARN_MAP and TINYHLDS_LEARN_NAV set"]
fn the_file_is_the_one_of_the_reference_server() {
    let path = file("TINYHLDS_LEARN_MAP");
    let bsp = std::fs::read(&path).expect("read the map");
    let expected = std::fs::read(file("TINYHLDS_LEARN_NAV")).expect("read the .nav file");
    let map = path.file_stem().and_then(|name| name.to_str());
    let map = map.expect("a map name").to_string();
    let folder = path.parent().and_then(|maps| maps.parent());
    let fs = GameFs::of_game(folder.expect("the game folder"));
    let mut server = Server::new(Game::default());
    let loaded = server.spawn_server(&map, &bsp, 32, &fs);
    assert!(loaded.is_ok(), "the map loads");
    server.activate();

    let mut world = World {
        sv: &server.sv,
        map,
        bsp_size: bsp.len() as i32,
        learner: Learner {
            entity: 1,
            origin: [0.0; 3],
            is_crouching: false,
        },
        now: 0.0,
        file: Some(expected.clone()),
    };
    let mut reference = NavMesh::default();
    assert_eq!(reference.load(&mut world), NavErrorType::Ok);

    // The file does not say at which spawn point the bot stood. The areas do.
    let starts: Vec<Vec3> = world
        .entities()
        .filter(|(_, v)| v.classname.starts_with("info_player"))
        // GetPlayerSpawnSpot puts a player one unit above the point.
        .map(|(_, v)| [v.origin[0], v.origin[1], v.origin[2] + 1.0])
        .collect();
    let mut closest = (0, [0.0; 3]);
    for &origin in &starts {
        let mesh = learn(&mut world, origin, |mesh| mesh.areas().next().is_none());
        let (ours, theirs) = (areas(&mesh), areas(&reference));
        let same = theirs.iter().filter(|area| ours.contains(area)).count();
        println!(
            "{same} of {} areas from {origin:?}, {} found",
            theirs.len(),
            ours.len()
        );
        if same > closest.0 {
            closest = (same, origin);
        }
        if ours == theirs {
            break;
        }
    }
    let (_, origin) = closest;
    println!("the bot started at {origin:?}");
    learn(&mut world, origin, |_| true);
    if world.file.as_ref() != Some(&expected) {
        let ours = std::env::temp_dir().join(format!("{}.nav", world.map));
        std::fs::write(&ours, world.file.unwrap_or_default()).expect("write our file");
        panic!("a byte differs: see {}", ours.display());
    }
}

/// Learns the map from a spawn point, as long as `go_on` says so.
fn learn(world: &mut World, origin: Vec3, go_on: fn(&NavMesh) -> bool) -> NavMesh {
    world.learner.origin = origin;
    world.file = None;
    let mut mesh = NavMesh::default();
    mesh.load(world);
    let mut learner = MapLearner::start(&mut mesh, world).expect("there is a floor");
    while go_on(&mesh) && learner.update(&mut mesh, world) {}
    mesh
}

/// The number and the corners of each area, in the order of the file.
fn areas(mesh: &NavMesh) -> Vec<(u32, [f32; 8])> {
    let areas = mesh.areas().map(|(_, area)| {
        let ([x1, y1, z1], [x2, y2, z2]) = (area.extent.lo, area.extent.hi);
        (area.id, [x1, y1, z1, x2, y2, z2, area.ne_z, area.sw_z])
    });
    areas.collect()
}
